package main

import (
	"bytes"
	"crypto/mldsa"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"reflect"
	"regexp"
	"sort"

	"github.com/bobg/scp"
)

const handoffNetwork = "silt-scp-private-handoff-v1"
const terminalHeight = 400000
const maxSigners = 64

var memberName = regexp.MustCompile("^[A-Za-z0-9_-]{1,64}$")

type successorRoster struct {
	Successor   *successorRoster      `json:"successor,omitempty"`
	StartHeight uint32                `json:"startHeight"`
	Threshold   int                   `json:"threshold"`
	PublicKeys  map[scp.NodeID][]byte `json:"publicKeys"`
}

type handoffAnchor struct {
	Genesis    string                `json:"genesis"`
	Terminal   string                `json:"terminal"`
	Threshold  int                   `json:"threshold"`
	PublicKeys map[scp.NodeID][]byte `json:"publicKeys"`
	Successor  *successorRoster      `json:"successor,omitempty"`
}

type handoffTrust struct {
	commitment [32]byte
	next       *handoffTrust
	handoffAnchor
	session string
	ids     []scp.NodeID
	keys    map[scp.NodeID]*mldsa.PublicKey
}

// A duplicate roster identity must never be resolved differently by the signer
// and the independently implemented wallet or importing node.
func decodeAnchor(raw []byte) (handoffAnchor, error) {
	var anchor handoffAnchor
	if len(raw) > 1<<20 {
		return anchor, errors.New("oversized trust file")
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	var readObject func(string) error
	readObject = func(kind string) error {
		token, err := d.Token()
		if err != nil || token != json.Delim('{') {
			return errors.New("expected a trust object")
		}
		seen := make(map[string]bool)
		for d.More() {
			token, err = d.Token()
			name, ok := token.(string)
			if err != nil || !ok || seen[name] {
				return errors.New("invalid or duplicate trust field")
			}
			seen[name] = true
			if (kind == "anchor" || kind == "successor") && name == "successor" {
				if err := readObject("successor"); err != nil {
					return err
				}
			} else if kind != "keys" && name == "publicKeys" {
				if err := readObject("keys"); err != nil {
					return err
				}
			} else {
				if kind == "anchor" && name != "genesis" && name != "terminal" && name != "threshold" || kind == "successor" && name != "startHeight" && name != "threshold" {
					return errors.New("unknown trust field")
				}
				var value json.RawMessage
				if err := d.Decode(&value); err != nil {
					return err
				}
			}
		}
		_, err = d.Token()
		return err
	}
	if err := readObject("anchor"); err != nil {
		return anchor, err
	}
	if _, err := d.Token(); err != io.EOF {
		return anchor, errors.New("extra trust data")
	}
	err := json.Unmarshal(raw, &anchor)
	return anchor, err
}

func newTrust(a handoffAnchor) (*handoffTrust, error) {
	previous := uint32(terminalHeight + 1)
	count := 0
	for next := a.Successor; next != nil; next = next.Successor {
		count++
		if next.StartHeight <= previous || count > 16 {
			return nil, errors.New("invalid or oversized quorum rotation schedule")
		}
		previous = next.StartHeight
	}
	return makeTrust(a)
}

func makeTrust(a handoffAnchor) (*handoffTrust, error) {
	return makeBoundedTrust(a, maxSigners)
}

// Dynamic private chains derive a fresh roster from each finalized parent.
// Existing handoff files retain their original roster bound.
func makeBoundedTrust(a handoffAnchor, limit int) (*handoffTrust, error) {
	if !validDigest(a.Genesis) || !validDigest(a.Terminal) || len(a.PublicKeys) == 0 || len(a.PublicKeys) > limit || a.Threshold <= len(a.PublicKeys)/2 || a.Threshold > len(a.PublicKeys) {
		return nil, errors.New("invalid genesis, terminal or intersecting fixed quorum")
	}
	t := &handoffTrust{handoffAnchor: a, keys: make(map[scp.NodeID]*mldsa.PublicKey)}
	hash := sha256.New()
	hash.Write([]byte("silt-scp/private-handoff/v1\x00"))
	for _, value := range []string{a.Genesis, a.Terminal} {
		raw, _ := hex.DecodeString(value)
		hash.Write(raw)
	}
	roster := sha256.New()
	roster.Write([]byte("silt-scp/roster/v1\x00"))
	framing := io.MultiWriter(hash, roster)
	put16 := func(n int) { framing.Write(binary.BigEndian.AppendUint16(nil, uint16(n))) }
	put16(a.Threshold)
	put16(len(a.PublicKeys))
	seen := make(map[string]bool)
	for id, raw := range a.PublicKeys {
		if !memberName.MatchString(string(id)) || seen[string(raw)] {
			return nil, errors.New("invalid or duplicate authority identity")
		}
		key, err := mldsa.NewPublicKey(mldsa.MLDSA65(), raw)
		if err != nil {
			return nil, err
		}
		seen[string(raw)] = true
		t.keys[id] = key
		t.ids = append(t.ids, id)
	}
	sort.Slice(t.ids, func(i, j int) bool { return t.ids[i] < t.ids[j] })
	for _, id := range t.ids {
		put16(len(id))
		framing.Write([]byte(id))
		framing.Write(a.PublicKeys[id])
	}
	t.session = hex.EncodeToString(hash.Sum(nil))
	copy(t.commitment[:], roster.Sum(nil))
	if a.Successor != nil {
		next := a.Successor
		if next.StartHeight <= terminalHeight+1 {
			return nil, errors.New("successor must follow a founding slot")
		}
		var err error
		t.next, err = makeTrust(handoffAnchor{Genesis: a.Genesis, Terminal: a.Terminal, Threshold: next.Threshold, PublicKeys: next.PublicKeys, Successor: next.Successor})
		if err != nil {
			return nil, err
		}
		plan := sha256.New()
		plan.Write([]byte("silt-scp/schedule/v1\x00"))
		plan.Write(t.commitment[:])
		plan.Write(binary.BigEndian.AppendUint32(nil, next.StartHeight))
		plan.Write(t.next.commitment[:])
		copy(t.commitment[:], plan.Sum(nil))
		h := sha256.New()
		h.Write([]byte("silt-scp/private-handoff-scheduled/v1\x00"))
		gen, _ := hex.DecodeString(a.Genesis)
		terminal, _ := hex.DecodeString(a.Terminal)
		h.Write(gen)
		h.Write(terminal)
		h.Write(t.commitment[:])
		t.session = hex.EncodeToString(h.Sum(nil))
		for child := t.next; child != nil; child = child.next {
			child.session = t.session
		}
	}
	return t, nil
}

func (t *handoffTrust) at(height int) *handoffTrust {
	if t.next != nil && height >= int(t.Successor.StartHeight) {
		return t.next.at(height)
	}
	return t
}

func (t *handoffTrust) quorum(self scp.NodeID) scp.QSet {
	q := scp.QSet{T: t.Threshold - 1, M: make([]scp.QSetMember, 0, len(t.ids)-1)}
	for _, id := range t.ids {
		if id != self {
			id := id
			q.M = append(q.M, scp.QSetMember{N: &id})
		}
	}
	return q
}

type wireEnvelope struct {
	Statement []byte `json:"statement"`
	Signature []byte `json:"signature"`
}

type handoffCertificate struct {
	Slot      int            `json:"slot"`
	Value     string         `json:"value"`
	Envelopes []wireEnvelope `json:"envelopes"`
}

func (t *handoffTrust) sign(key *mldsa.PrivateKey, id scp.NodeID, msg *scp.Msg) (wireEnvelope, error) {
	if msg.V != id {
		return wireEnvelope{}, errors.New("cannot sign for another validator")
	}
	raw, err := json.Marshal(signedStatement{handoffNetwork, t.session, msg.I, id, msg.Q, phase(msg.T), msg.T})
	if err != nil {
		return wireEnvelope{}, err
	}
	sig, err := key.Sign(rand.Reader, raw, &mldsa.Options{Context: signatureDomain})
	return wireEnvelope{raw, sig}, err
}

type wireBallot struct {
	N int
	X *string
}

func (b wireBallot) ballot(allowed map[string]bool) (scp.Ballot, error) {
	if b.N == 0 && b.X == nil {
		return scp.ZeroBallot, nil
	}
	if b.N <= 0 || b.N > 2147483647 || b.X == nil || !allowed[*b.X] {
		return scp.ZeroBallot, errors.New("invalid or unapproved ballot")
	}
	return scp.Ballot{N: b.N, X: digest(*b.X)}, nil
}

func wireValues(values []string, allowed map[string]bool) (scp.ValueSet, error) {
	if values == nil {
		return nil, nil
	}
	if len(values) > len(allowed) {
		return nil, errors.New("unapproved nomination")
	}
	result := make(scp.ValueSet, len(values))
	for i, v := range values {
		if !allowed[v] || i > 0 && values[i-1] >= v {
			return nil, errors.New("unknown or unordered nomination")
		}
		result[i] = digest(v)
	}
	return result, nil
}

func parseTopic(name string, raw json.RawMessage, allowed map[string]bool) (scp.Topic, error) {
	var w struct {
		X, Y        []string
		B, P, PP, C wireBallot
		CN, HN, PN  int
	}
	if err := json.Unmarshal(raw, &w); err != nil {
		return nil, err
	}
	x, err := wireValues(w.X, allowed)
	if err != nil {
		return nil, err
	}
	y, err := wireValues(w.Y, allowed)
	if err != nil {
		return nil, err
	}
	if w.CN < 0 || w.HN < 0 || w.PN < 0 || w.HN > 2147483647 || w.PN > 2147483647 || w.CN > w.HN {
		return nil, errors.New("invalid ballot interval")
	}
	if len(x.Intersection(y)) != 0 {
		return nil, errors.New("nomination already accepted")
	}
	n := scp.NomTopic{X: x, Y: y}
	b, err := w.B.ballot(allowed)
	if err != nil {
		return nil, err
	}
	p, err := w.P.ballot(allowed)
	if err != nil {
		return nil, err
	}
	pp, err := w.PP.ballot(allowed)
	if err != nil {
		return nil, err
	}
	prep := scp.PrepTopic{B: b, P: p, PP: pp, HN: w.HN, CN: w.CN}
	if name == "prepare" || name == "nominate_prepare" {
		if b.IsZero() || w.HN > b.N || p.N > b.N || !pp.IsZero() && !pp.Less(p) {
			return nil, errors.New("invalid prepare")
		}
	}
	switch name {
	case "nominate":
		if len(x)+len(y) == 0 {
			return nil, errors.New("empty nomination")
		}
		return &n, nil
	case "nominate_prepare":
		return &scp.NomPrepTopic{NomTopic: n, PrepTopic: prep}, nil
	case "prepare":
		return &prep, nil
	case "confirm":
		if b.IsZero() || w.CN < 1 || w.PN < 1 {
			return nil, errors.New("empty confirm")
		}
		return &scp.CommitTopic{B: b, PN: w.PN, HN: w.HN, CN: w.CN}, nil
	case "externalize":
		c, err := w.C.ballot(allowed)
		if err != nil || c.IsZero() || c.N > w.HN {
			return nil, errors.New("invalid externalize interval")
		}
		return &scp.ExtTopic{C: c, HN: w.HN}, nil
	default:
		return nil, errors.New("unknown SCP phase")
	}
}

func (t *handoffTrust) open(env wireEnvelope, height int, value string) (*scp.Msg, error) {
	return t.openApproved(env, height, map[string]bool{value: true})
}

func (t *handoffTrust) openApproved(env wireEnvelope, height int, allowed map[string]bool) (*scp.Msg, error) {
	if len(env.Statement) > 16384 || len(env.Signature) != 3309 {
		return nil, errors.New("invalid envelope length")
	}
	var s struct {
		Network, Session string
		Slot             scp.SlotID
		Sender           scp.NodeID
		Quorum           scp.QSet
		Phase            string
		Topic            json.RawMessage
	}
	if err := json.Unmarshal(env.Statement, &s); err != nil {
		return nil, err
	}
	key := t.keys[s.Sender]
	if key == nil || s.Network != handoffNetwork || s.Session != t.session || int(s.Slot) != height || !reflect.DeepEqual(s.Quorum, t.quorum(s.Sender)) {
		return nil, errors.New("statement outside the trusted chain, height or quorum")
	}
	if err := mldsa.Verify(key, env.Statement, env.Signature, &mldsa.Options{Context: signatureDomain}); err != nil {
		return nil, err
	}
	topic, err := parseTopic(s.Phase, s.Topic, allowed)
	if err != nil {
		return nil, err
	}
	canonical, err := json.Marshal(signedStatement{s.Network, s.Session, s.Slot, s.Sender, s.Quorum, s.Phase, topic})
	if err != nil || !bytes.Equal(canonical, env.Statement) {
		return nil, errors.New("noncanonical SCP statement")
	}
	return scp.NewMsg(s.Sender, s.Slot, s.Quorum, topic), nil
}

func (t *handoffTrust) check(cert handoffCertificate, height int, value string) error {
	if cert.Slot != height || cert.Value != value || len(cert.Envelopes) < t.Threshold || len(cert.Envelopes) > len(t.ids) {
		return errors.New("certificate height, value or vote count disagrees")
	}
	seen := map[scp.NodeID]bool{}
	for _, e := range cert.Envelopes {
		m, err := t.open(e, height, value)
		if err != nil {
			return err
		}
		if _, ok := m.T.(*scp.ExtTopic); !ok || seen[m.V] {
			return fmt.Errorf("missing unique final vote for %s", m.V)
		}
		seen[m.V] = true
	}
	return nil
}
