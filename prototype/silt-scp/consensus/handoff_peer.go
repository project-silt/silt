package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/mldsa"
	"encoding/gob"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/bobg/scp"
)

func init() { gob.Register(digest("")) }

type slotJournal struct {
	Approved    map[string]bool             `json:"approved"`
	Snapshot    []byte                      `json:"snapshot,omitempty"`
	Last        *wireEnvelope               `json:"last,omitempty"`
	Collect     bool                        `json:"collect,omitempty"`
	PeerFinal   map[scp.NodeID]wireEnvelope `json:"peerFinal,omitempty"`
	Certificate *handoffCertificate         `json:"certificate,omitempty"`
}

type signerState struct {
	Witness         string              `json:"witness,omitempty"`
	Generation      uint64              `json:"generation,omitempty"`
	Session         string              `json:"session"`
	Id              scp.NodeID          `json:"id"`
	Height          int                 `json:"height"`
	Head            string              `json:"head"`
	Pending         string              `json:"pending,omitempty"`
	Slot            *slotJournal        `json:"slot,omitempty"`
	LastCertificate *handoffCertificate `json:"lastCertificate,omitempty"`
	LastApproved    map[string]bool     `json:"lastApproved,omitempty"`
}

func saveSigner(path string, state signerState) error {
	tmp, err := os.CreateTemp(filepath.Dir(path), ".scp-state-")
	if err != nil {
		return err
	}
	defer os.Remove(tmp.Name())
	if err = json.NewEncoder(tmp).Encode(state); err == nil {
		err = tmp.Sync()
	}
	closeErr := tmp.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if err = os.Rename(tmp.Name(), path); err != nil {
		return err
	}
	dir, err := os.Open(filepath.Dir(path))
	if err != nil {
		return err
	}
	defer dir.Close()
	return dir.Sync()
}

func loadSigner(path string, t *handoffTrust, id scp.NodeID) (signerState, error) {
	s := signerState{Session: t.session, Id: id, Height: terminalHeight, Head: t.Terminal}
	b, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return s, saveSigner(path, s)
	}
	if err != nil {
		return s, err
	}
	s = signerState{}
	if err = json.Unmarshal(b, &s); err != nil {
		return s, err
	}
	if s.Session != t.session || s.Id != id || s.Height < terminalHeight || !validDigest(s.Head) || s.Height == terminalHeight && s.Head != t.Terminal || s.Pending != "" && !validDigest(s.Pending) {
		return s, errors.New("inconsistent saved signer state")
	}
	if s.Slot != nil {
		if c := s.Slot.Certificate; c != nil {
			if !s.Slot.Approved[c.Value] || t.at(s.Height+1).check(*c, s.Height+1, c.Value) != nil {
				return s, errors.New("invalid pending certificate in signer journal")
			}
		}
		if len(s.Slot.PeerFinal) > len(t.at(s.Height+1).ids) {
			return s, errors.New("oversized final vote journal")
		}
		if !s.Slot.Approved[s.Pending] || len(s.Slot.Approved) > 16 || (len(s.Slot.Snapshot) != 0) != (s.Slot.Last != nil) {
			return s, errors.New("incomplete saved SCP slot")
		}
		for v, approved := range s.Slot.Approved {
			if !approved || !validDigest(v) {
				return s, errors.New("invalid approved candidate")
			}
		}
	}
	if s.LastCertificate != nil {
		if err := t.at(s.Height).check(*s.LastCertificate, s.Height, s.Head); err != nil {
			return s, err
		}
	}
	return s, nil
}

type peerInput struct {
	CollectCertificate bool               `json:"collectCertificate,omitempty"`
	Op                 string             `json:"op"`
	Height             int                `json:"height"`
	Parent             string             `json:"parent"`
	Value              string             `json:"value"`
	Envelope           wireEnvelope       `json:"envelope"`
	Certificate        handoffCertificate `json:"certificate"`
	Header             []byte             `json:"header"`
}

func newHandoffSeed(path string, out io.Writer) error {
	key, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		return err
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	if _, err = fmt.Fprintln(f, hex.EncodeToString(key.Bytes())); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return json.NewEncoder(out).Encode(map[string][]byte{"publicKey": key.PublicKey().Bytes()})
}

func serveHandoff(config, name, seedPath, statePath, witnessDir string, in io.Reader, out io.Writer) error {
	return servePinnedHandoff(config, name, seedPath, statePath, witnessDir, "", in, out)
}

func servePinnedHandoff(config, name, seedPath, statePath, witnessDir, witnessID string, in io.Reader, out io.Writer) error {
	buf, err := os.ReadFile(config)
	if err != nil {
		return err
	}
	anchor, err := decodeAnchor(buf)
	if err != nil {
		return err
	}
	plan, err := newTrust(anchor)
	if err != nil {
		return err
	}
	id := scp.NodeID(name)
	text, err := os.ReadFile(seedPath)
	if err != nil {
		return err
	}
	seed, err := hex.DecodeString(strings.TrimSpace(string(text)))
	if err != nil {
		return err
	}
	key, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
	if err != nil {
		return err
	}
	return serveRosterSlot(plan, id, key, statePath, witnessDir, witnessID, terminalHeight, in, out)
}

// The caller resolves plan from the local SDK's finalized parent. Each bonded
// slot has its own durable journal bound to that parent, roster and identity.
func serveRosterSlot(plan *handoffTrust, id scp.NodeID, key *mldsa.PrivateKey, statePath, witnessDir, witnessID string, parentHeight int, in io.Reader, out io.Writer) error {
	known := false
	for generation := plan; generation != nil; generation = generation.next {
		if bytes.Equal(key.PublicKey().Bytes(), generation.PublicKeys[id]) {
			known = true
			break
		}
	}
	if !known {
		return errors.New("seed does not own the configured authority")
	}
	lock, s, err := openJournal(statePath, plan, id, key.PublicKey().Bytes())
	if err != nil {
		return err
	}
	defer lock.Close()
	if parentHeight > terminalHeight && s.Generation == 0 && s.Witness == "" && s.Height == terminalHeight && s.Pending == "" {
		s.Height = parentHeight
	}
	witness, err := openPinnedWitness(witnessDir, statePath, plan, id, key.PublicKey().Bytes(), &s, witnessID)
	if err != nil {
		return err
	}
	defer witness.lock.Close()
	enc := json.NewEncoder(out)
	output := func(event string, fields map[string]any) error {
		fields["event"] = event
		fields["id"] = id
		return enc.Encode(fields)
	}
	if err = output("ready", map[string]any{"height": s.Height, "head": s.Head, "pending": s.Pending, "session": plan.session, "certificate": s.LastCertificate}); err != nil {
		return err
	}
	lines := make(chan []byte)
	scanErr := make(chan error, 1)
	go func() {
		scan := bufio.NewScanner(in)
		scan.Buffer(make([]byte, 8192), 2<<20)
		for scan.Scan() {
			lines <- bytes.Clone(scan.Bytes())
		}
		scanErr <- scan.Err()
		close(lines)
	}()
	var n *scp.Node
	var cancel context.CancelFunc
	type emission struct {
		msg      *scp.Msg
		snapshot []byte
		err      error
	}
	var outgoing chan emission
	var allowed map[string]bool
	reported := false
	reportCertificate := func() error {
		if reported || s.Slot == nil || !s.Slot.Collect || len(s.Slot.PeerFinal)+1 < plan.at(s.Height+1).Threshold {
			return nil
		}
		c := s.Slot.Certificate
		if c == nil {
			c, err = s.Slot.certificate(plan.at(s.Height+1), s.Height+1, id)
			if err != nil || c == nil {
				return err
			}
			s.Slot.Certificate = c
			if err = witness.save(&s); err != nil {
				return err
			}
		}
		reported = true
		return output("certificate", map[string]any{"height": c.Slot, "certificate": c})
	}
	defer func() {
		if cancel != nil {
			cancel()
		}
	}()
	for {
		t := plan.at(s.Height + 1)
		select {
		case e := <-outgoing:
			if e.err != nil {
				return e.err
			}
			msg := e.msg
			if msg == nil {
				return errors.New("unexpected closed engine")
			}
			wire, err := t.sign(key, id, msg)
			if err != nil {
				return err
			}
			// Verify the exact bytes before feeding the singleton's own vote back.
			local, err := t.openApproved(wire, s.Height+1, allowed)
			if err != nil {
				return fmt.Errorf("local node produced an inadmissible message: %w", err)
			}
			if s.Slot != nil {
				s.Slot.Snapshot, s.Slot.Last = e.snapshot, &wire
				if err = witness.save(&s); err != nil {
					return err
				}
			}
			if err = output("envelope", map[string]any{"height": s.Height + 1, "phase": phase(msg.T), "envelope": wire}); err != nil {
				return err
			}
			if _, ok := local.T.(*scp.ExtTopic); ok {
				if err = reportCertificate(); err != nil {
					return err
				}
			}
			if len(t.ids) == 1 {
				if _, done := local.T.(*scp.ExtTopic); !done {
					n.Handle(local)
				}
			}
		case line, ok := <-lines:
			if !ok {
				return <-scanErr
			}
			var input peerInput
			issue := json.Unmarshal(line, &input)
			if issue == nil {
				switch input.Op {
				case "start":
					if !bytes.Equal(key.PublicKey().Bytes(), t.PublicKeys[id]) {
						issue = errors.New("identity is outside the active generation")
						break
					}
					if plan.next != nil {
						issue = checkHeader(input.Header, s.Head, input.Height, input.Value)
						if issue != nil {
							break
						}
					}
					if input.Height != s.Height+1 || input.Parent != s.Head || !validDigest(input.Value) || s.Pending != "" && s.Pending != input.Value {
						issue = errors.New("start does not extend the checkpoint or disagrees with the durable candidate")
						break
					}
					if n != nil {
						issue = errors.New("slot is already running")
						break
					}
					// Complete this write before the engine can emit its first vote.
					newState := s
					if s.Pending == "" {
						newState.Slot = &slotJournal{Approved: map[string]bool{input.Value: true}, Collect: input.CollectCertificate}
					}
					reported = false
					newState.Pending = input.Value
					if err = witness.save(&newState); err != nil {
						return err
					}
					s = newState
					allowed = map[string]bool{s.Pending: true}
					if s.Slot != nil {
						allowed = s.Slot.Approved
					}
					outgoing = make(chan emission, 16)
					q := t.quorum(id)
					// G hashes the previous commitment to choose nomination priorities.
					// At launch that commitment is the pinned terminal PoW block.
					parent := &scp.ExtTopic{C: scp.Ballot{N: 1, X: digest(s.Head)}, HN: 1}
					n = scp.NewUniformNode(id, q, nil, map[scp.SlotID]*scp.ExtTopic{scp.SlotID(s.Height): parent})
					var ctx context.Context
					ctx, cancel = context.WithCancel(context.Background())
					ch := outgoing
					n.OnEmit = func(slot *scp.Slot, msg *scp.Msg) {
						data, e := scp.SaveSlot(slot, msg)
						select {
						case ch <- emission{msg, data, e}:
						case <-ctx.Done():
						}
					}
					var restored *scp.Msg
					if s.Slot != nil && s.Slot.Last != nil {
						// Authenticate and publish the exact bytes that were durable before the crash.
						local, e := t.openApproved(*s.Slot.Last, input.Height, allowed)
						if e != nil || local.V != id {
							return errors.New("invalid saved local envelope")
						}
						restored, err = n.RestoreSlot(scp.SlotID(input.Height), s.Slot.Snapshot)
						if err != nil {
							return err
						}
						if phase(local.T) != phase(restored.T) || local.T.String() != restored.T.String() {
							return errors.New("snapshot disagrees with saved envelope")
						}
					}
					go n.Run(ctx)
					if restored == nil {
						n.Handle(scp.NewMsg(id, scp.SlotID(input.Height), q, &scp.NomTopic{X: scp.ValueSet{digest(input.Value)}}))
					}
					if err = output("started", map[string]any{"height": input.Height}); err != nil {
						return err
					}
					if restored != nil {
						if err = output("envelope", map[string]any{"height": input.Height, "phase": phase(restored.T), "envelope": s.Slot.Last}); err != nil {
							return err
						}
						if _, done := restored.T.(*scp.ExtTopic); len(t.ids) == 1 && !done {
							n.Handle(restored)
						}
						if err = reportCertificate(); err != nil {
							return err
						}
					}
				case "approve":
					// A private local operator supplies this only after SDK block execution.
					if n == nil || s.Slot == nil || input.Height != s.Height+1 || input.Parent != s.Head {
						issue = errors.New("approval requires a current recoverable slot")
						break
					}
					if issue = checkHeader(input.Header, s.Head, input.Height, input.Value); issue != nil {
						break
					}
					if allowed[input.Value] {
						break
					}
					if len(allowed) >= 16 {
						issue = errors.New("slot candidate limit")
						break
					}
					allowed[input.Value] = true
					if err = witness.save(&s); err != nil {
						return err
					}
				case "deliver":
					// Out-of-order TCP streams may still carry the checkpoint we just
					// accepted. Authenticate the duplicate and suppress reprocessing.
					var slotHint struct{ Slot int }
					if json.Unmarshal(input.Envelope.Statement, &slotHint) == nil && slotHint.Slot == s.Height && s.Height > terminalHeight {
						approved := s.LastApproved
						if approved == nil {
							approved = map[string]bool{s.Head: true}
						}
						_, issue = plan.at(s.Height).openApproved(input.Envelope, s.Height, approved)
						break
					}
					if n == nil {
						issue = errors.New("no running slot")
						break
					}
					var msg *scp.Msg
					msg, issue = t.openApproved(input.Envelope, s.Height+1, allowed)
					if issue == nil {
						if msg.V == id {
							issue = errors.New("external loopback of own message")
							break
						}
						if _, ok := msg.T.(*scp.ExtTopic); ok && s.Slot != nil && s.Slot.Collect {
							if s.Slot.PeerFinal == nil {
								s.Slot.PeerFinal = make(map[scp.NodeID]wireEnvelope)
							}
							if _, seen := s.Slot.PeerFinal[msg.V]; !seen {
								s.Slot.PeerFinal[msg.V] = input.Envelope
								if err = witness.save(&s); err != nil {
									return err
								}
								if err = reportCertificate(); err != nil {
									return err
								}
							}
						}
						n.Handle(msg)
					}
				case "observe":
					// A newly enrolled peer imports each finalized parent from the
					// pinned terminal. Both header linkage and old quorum are checked.
					if n != nil || s.Pending != "" {
						issue = errors.New("cannot observe over a running vote or lock")
						break
					}
					c := input.Certificate
					if c.Slot != s.Height+1 {
						issue = errors.New("certificate skips the local checkpoint")
						break
					}
					issue = checkHeader(input.Header, s.Head, c.Slot, c.Value)
					if issue == nil {
						issue = t.check(c, c.Slot, c.Value)
					}
					if issue != nil {
						break
					}
					newState := s
					newState.Height++
					newState.Head = c.Value
					newState.LastCertificate = &c
					newState.LastApproved = nil
					if err = witness.save(&newState); err != nil {
						return err
					}
					s = newState
					if err = output("observed", map[string]any{"height": s.Height, "head": s.Head}); err != nil {
						return err
					}
				case "advance":
					if n == nil {
						issue = errors.New("no locally checked candidate")
						break
					}
					value := input.Certificate.Value
					if !allowed[value] {
						issue = errors.New("certificate for an unapproved candidate")
						break
					}
					if s.Slot != nil && s.Slot.Last != nil {
						last, e := t.openApproved(*s.Slot.Last, s.Height+1, allowed)
						if e != nil {
							return e
						}
						if ext, ok := last.T.(*scp.ExtTopic); ok && ext.C.X.String() != value {
							issue = errors.New("certificate conflicts with local externalization")
							break
						}
					}
					issue = t.check(input.Certificate, s.Height+1, value)
					if issue != nil {
						break
					}
					newState := s
					newState.Height++
					newState.Head = value
					newState.LastCertificate = &input.Certificate
					newState.LastApproved = allowed
					newState.Slot = nil
					newState.Pending = ""
					if err = witness.save(&newState); err != nil {
						return err
					}
					s = newState
					cancel()
					cancel = nil
					n = nil
					outgoing = nil
					if err = output("advanced", map[string]any{"height": s.Height, "head": s.Head}); err != nil {
						return err
					}
				default:
					issue = errors.New("unknown peer operation")
				}
			}
			if issue != nil {
				if err = output("error", map[string]any{"error": issue.Error()}); err != nil {
					return err
				}
			}
		}
	}
}
