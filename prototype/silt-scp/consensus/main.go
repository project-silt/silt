// silt-scp-slots runs isolated experiments with the Go SCP implementation.
// Peer identities are authenticated by ML-DSA-65 over in-memory messages.
package main

import (
	"bufio"
	"context"
	"crypto/mldsa"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"log"
	"os"
	"reflect"
	"sort"
	"strings"
	"time"

	"github.com/bobg/scp"
)

type request struct {
	Height      int                     `json:"height"`
	Parent      string                  `json:"parent"`
	Value       string                  `json:"value"`
	Offline     []string                `json:"offline"`
	Nominations map[scp.NodeID]string   `json:"nominations,omitempty"`
	Admissible  map[scp.NodeID][]string `json:"admissible,omitempty"`
}

type receipt struct {
	Height             int                     `json:"height"`
	Parent             string                  `json:"parent"`
	Value              string                  `json:"value"`
	Status             string                  `json:"status"`
	ExternalizedBy     []string                `json:"externalized_by"`
	Messages           map[string]int          `json:"phase_messages"`
	VerifiedDeliveries int                     `json:"verified_mldsa65_deliveries"`
	ElapsedMS          int64                   `json:"elapsed_ms"`
	Rejected           map[scp.NodeID]int      `json:"rejected_value_deliveries,omitempty"`
	SignedNominations  map[scp.NodeID][]string `json:"signed_nomination_values,omitempty"`
}

var identities = []scp.NodeID{"founder", "v1", "v2", "v3", "v4", "v5", "v6"}

type network struct {
	nodes     map[scp.NodeID]*scp.Node
	out       chan *envelope
	public    map[scp.NodeID]*mldsa.PublicKey
	session   string
	verified  int
	heads     map[scp.NodeID]int
	commits   map[int]map[scp.NodeID]*envelope
	pending   map[scp.NodeID]*envelope
	height    int
	head      string
	candidate string
	policies  map[int]*candidatePolicy
	send      map[scp.NodeID]chan<- *scp.Msg
	rejected  map[scp.NodeID]int
}

func newNetwork() *network {
	var session [32]byte
	rand.Read(session[:])
	n := &network{
		nodes: make(map[scp.NodeID]*scp.Node), out: make(chan *envelope, 2048), public: make(map[scp.NodeID]*mldsa.PublicKey), session: hex.EncodeToString(session[:]),
		heads: make(map[scp.NodeID]int), commits: make(map[int]map[scp.NodeID]*envelope),
		pending: make(map[scp.NodeID]*envelope), head: strings.Repeat("0", 64),
		policies: make(map[int]*candidatePolicy), send: make(map[scp.NodeID]chan<- *scp.Msg),
	}
	for _, id := range identities {
		q := scp.QSet{T: 4} // A slice is this node plus four of its six peers.
		for i := range identities {
			if identities[i] != id {
				q.M = append(q.M, scp.QSetMember{N: &identities[i]})
			}
		}
		key, err := mldsa.GenerateKey(mldsa.MLDSA65())
		if err != nil {
			panic(err)
		}
		n.public[id] = key.PublicKey()
		local := make(chan *scp.Msg, 256)
		n.send[id] = local
		go signOutgoing(n.session, id, key, local, n.out)
		node := scp.NewNode(id, q, local, nil)
		n.nodes[id] = node
		go node.Run(context.Background())
	}
	return n
}

func (n *network) deliver(id scp.NodeID, m *envelope) error {
	if err := verify(n.session, n.public, m); err != nil {
		return err
	}
	n.verified++
	if !n.policies[int(m.I)].accepts(id, m.T) {
		n.rejected[id]++
		return nil
	}
	n.nodes[id].Handle(m.Msg)
	return nil
}

// Restore an isolated peer from the externalize messages emitted in prior slots.
// The peer must itself externalize each value before it can participate now.
func (n *network) catchUp(id scp.NodeID, timeout time.Duration) error {
	for n.heads[id] < n.height {
		h := n.heads[id] + 1
		for _, m := range n.commits[h] {
			if !n.policies[h].accepts(id, m.T) {
				return fmt.Errorf("peer %s cannot catch up to locally inadmissible history at %d", id, h)
			}
			if err := n.deliver(id, m); err != nil {
				return err
			}
		}
		timer := time.NewTimer(timeout)
		for n.heads[id] < h {
			select {
			case <-timer.C:
				return fmt.Errorf("peer %s did not catch up to %d", id, h)
			case m := <-n.out:
				if m.V != id || int(m.I) != h {
					continue
				}
				ext, ok := m.T.(*scp.ExtTopic)
				if !ok {
					continue
				}
				for _, historical := range n.commits[h] {
					if historical.T.(*scp.ExtTopic).C.X.String() != ext.C.X.String() {
						return fmt.Errorf("conflicting restored history at %d", h)
					}
				}
				if err := verify(n.session, n.public, m); err != nil {
					return err
				}
				n.heads[id] = h
			}
		}
		timer.Stop()
	}
	return nil
}

func (n *network) slot(r request, timeout time.Duration) (*receipt, error) {
	if r.Height != n.height+1 || r.Parent != n.head {
		return nil, errors.New("height or parent does not extend last externalized value")
	}
	app, err := n.policy(r)
	if err != nil {
		return nil, err
	}
	if n.candidate != "" && (r.Value != n.candidate || !reflect.DeepEqual(app, n.policies[r.Height])) {
		return nil, errors.New("retry must use the same pending candidate")
	}
	offline := make(map[scp.NodeID]bool)
	for _, name := range r.Offline {
		id := scp.NodeID(name)
		if n.nodes[id] == nil || offline[id] {
			return nil, fmt.Errorf("invalid or duplicate offline node %q", id)
		}
		offline[id] = true
	}
	priorVerified := n.verified
	n.rejected = make(map[scp.NodeID]int)
	n.policies[r.Height] = app
	live := make([]scp.NodeID, 0, len(identities))
	for _, id := range identities {
		if offline[id] {
			continue
		}
		if err := n.catchUp(id, timeout); err != nil {
			return nil, err
		}
		live = append(live, id)
	}

	started := time.Now()
	result := &receipt{Height: r.Height, Parent: r.Parent, Value: r.Value, ExternalizedBy: []string{}, Messages: make(map[string]int), Rejected: n.rejected, SignedNominations: make(map[scp.NodeID][]string)}
	n.candidate = r.Value
	if n.commits[r.Height] == nil {
		n.commits[r.Height] = make(map[scp.NodeID]*envelope)
	}
	for _, id := range live {
		node := n.nodes[id]
		initial := scp.NewMsg(id, scp.SlotID(r.Height), node.Q, &scp.NomTopic{X: scp.ValueSet{digest(app.initial[id])}})
		node.Handle(initial)
		// A test adversary can insist on advertising its divergent selection
		// immediately, even when it is not the upstream nomination round's leader.
		if app.initial[id] != r.Value {
			n.send[id] <- initial
		}
		// Redeliver current-slot messages after a simulated outage.
		for sender, m := range n.pending {
			if sender != id && !offline[sender] {
				if err := n.deliver(id, m); err != nil {
					return nil, err
				}
			}
		}
	}

	timer := time.NewTimer(timeout)
	defer timer.Stop()
	finish := func() *receipt {
		for _, id := range live {
			if m := n.commits[r.Height][id]; m != nil {
				result.ExternalizedBy = append(result.ExternalizedBy, string(id))
				result.Value = m.T.(*scp.ExtTopic).C.X.String()
			}
		}
		sort.Strings(result.ExternalizedBy)
		result.Status = "stalled"
		// All seven peers use self plus four of the other six. Five signed
		// externalizations of one value suffice even if a dissenting peer withholds.
		if len(result.ExternalizedBy) >= 5 {
			result.Status = "externalized"
			n.height, n.head, n.candidate = r.Height, result.Value, ""
			n.pending = make(map[scp.NodeID]*envelope)
		}
		result.VerifiedDeliveries = n.verified - priorVerified
		result.ElapsedMS = time.Since(started).Milliseconds()
		return result
	}
	for {
		select {
		case <-timer.C:
			return finish(), nil
		case m := <-n.out:
			if int(m.I) != r.Height || offline[m.V] {
				continue
			}
			n.pending[m.V] = m
			result.Messages[phase(m.T)]++
			if err := verify(n.session, n.public, m); err != nil {
				return nil, err
			}
			result.noteNominations(m)
			for _, peer := range live {
				if m.V != peer {
					if err := n.deliver(peer, m); err != nil {
						return nil, err
					}
				}
			}
			if ext, ok := m.T.(*scp.ExtTopic); ok {
				if err := verify(n.session, n.public, m); err != nil {
					return nil, err
				}
				if !app.accepts(m.V, m.T) {
					return nil, errors.New("peer externalized locally inadmissible value")
				}
				for _, prior := range n.commits[r.Height] {
					if ext.C.X.String() != prior.T.(*scp.ExtTopic).C.X.String() {
						return nil, errors.New("peers externalized conflicting values")
					}
				}
				n.commits[r.Height][m.V] = m
				n.heads[m.V] = r.Height
				count, eligible := 0, 0
				for _, id := range live {
					if app.allowed[id][ext.C.X.String()] {
						eligible++
					}
					if n.commits[r.Height][id] != nil {
						count++
					}
				}
				if count < 5 || count < eligible {
					continue
				}
				return finish(), nil
			}
		}
	}
}

func main() {
	timeout := flag.Duration("slot-timeout", 3*time.Second, "maximum observed time for each test slot")
	verbose := flag.Bool("verbose", false, "print the upstream SCP engine log to stderr")
	config := flag.String("handoff-config", "", "private trusted handoff anchor JSON")
	id := flag.String("handoff-id", "", "local peer id from the anchor")
	seed := flag.String("handoff-seed", "", "private hex ML-DSA-65 seed file")
	witness := flag.String("handoff-witness-dir", "", "persist a second signer journal on an independently restored volume")
	pin := flag.String("handoff-existing-witness", "", "recover from this provisioned witness identity; never initialize a replacement")
	state := flag.String("handoff-state", "", "local durable signer state file")
	commitment := flag.String("handoff-commitment", "", "show the genesis-independent roster commitment and anchored session")
	generate := flag.String("handoff-new-seed", "", "create a new private seed and print its public key")
	bondedKey := flag.String("bonded-validator", "", "run a bonded slot using an encrypted ML-DSA wallet")
	founderSeed := flag.String("private-bonded-founder", "", "run a singleton private SCP slot using the selected raw test seed")
	replayBond := flag.String("replay-private-bond-chain", "", "verify a private experiment archive on stdin from this pinned genesis hash")
	checkRetained := flag.Bool("verify-retained-ballot", false, "authenticate a retained slot statement against the parent roster")
	flag.Parse()
	if *checkRetained {
		if err := retainedValues(); err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
		return
	}
	if *bondedKey != "" {
		log.SetOutput(io.Discard)
		if err := encryptedValidator(*bondedKey); err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
		return
	}
	if *founderSeed != "" {
		log.SetOutput(io.Discard)
		if err := founderSlot(*founderSeed); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if *replayBond != "" {
		state, err := replayBondChain(os.Stdin, *replayBond)
		if err == nil {
			err = json.NewEncoder(os.Stdout).Encode(state)
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if !*verbose {
		log.SetOutput(io.Discard)
	}
	if *timeout <= 0 {
		fmt.Fprintln(os.Stderr, "positive timeout required")
		os.Exit(2)
	}
	scp.NomRoundInterval = 20 * time.Millisecond
	scp.DeferredUpdateInterval = 100 * time.Millisecond
	if *commitment != "" {
		buf, err := os.ReadFile(*commitment)
		if err == nil {
			var a handoffAnchor
			a, err = decodeAnchor(buf)
			if err == nil {
				var t *handoffTrust
				t, err = newTrust(a)
				if err == nil {
					err = json.NewEncoder(os.Stdout).Encode(map[string]string{"rosterCommitment": hex.EncodeToString(t.commitment[:]), "session": t.session})
				}
			}
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if *generate != "" || *config != "" || *id != "" || *state != "" || *seed != "" {
		var err error
		if *generate != "" {
			err = newHandoffSeed(*generate, os.Stdout)
		} else {
			err = servePinnedHandoff(*config, *id, *seed, *state, *witness, *pin, os.Stdin, os.Stdout)
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	n := newNetwork()
	enc := json.NewEncoder(os.Stdout)
	scan := bufio.NewScanner(os.Stdin)
	for scan.Scan() {
		var r request
		err := json.Unmarshal(scan.Bytes(), &r)
		var res *receipt
		if err == nil {
			res, err = n.slot(r, *timeout)
		}
		if err != nil {
			if err := enc.Encode(map[string]string{"status": "error", "error": err.Error()}); err != nil {
				os.Exit(1)
			}
			continue
		}
		if err := enc.Encode(res); err != nil {
			os.Exit(1)
		}
	}
	if err := scan.Err(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
