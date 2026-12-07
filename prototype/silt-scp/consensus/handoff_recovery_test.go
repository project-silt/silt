package main

import (
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"testing"
	"time"

	"github.com/bobg/scp"
	"golang.org/x/crypto/blake2b"
)

// Real signer journals and ML-DSA envelopes, two admissible sibling headers.
// Start in two disconnected pairs, reconnect, then restart a signer in CONFIRM.
func TestSplitHandoffRestartsAndFinalizesOneHeader(t *testing.T) {
	dir := t.TempDir()
	names := []string{"a", "b", "c", "d"}
	trust, _ := fixtureAnchor(t, dir, names, 3)
	h := terminalHeight + 1
	candidates := make([]peerInput, 2)
	for i := range candidates {
		header, _ := hex.DecodeString(trust.Terminal)
		header = binary.LittleEndian.AppendUint32(header, uint32(h)<<2|2)
		header = append(header, make([]byte, 64)...)
		header[len(header)-1] = byte(i)
		header = append(header, 4, 6, 'S', 'S', 'C', 'P', 0)
		hash := blake2b.Sum256(header)
		candidates[i] = peerInput{Op: "start", Height: h, Parent: trust.Terminal, Value: hex.EncodeToString(hash[:]), Header: header}
	}
	peers := make([]*testHandoffPeer, 4)
	defer func() {
		for _, p := range peers {
			if p != nil {
				p.close(t)
			}
		}
	}()
	start := func(i int) {
		p := startTestHandoff(t, dir, names[i])
		peers[i] = p
		if p.next(t).Event != "ready" {
			t.Fatal("expected restored head")
		}
		p.send(t, candidates[i/2])
		if p.next(t).Event != "started" {
			t.Fatal("could not start slot")
		}
	}
	for i := range peers {
		start(i)
	}
	// Simulate shutdown with their original divergent nomination persisted.
	for i, p := range peers {
		p.close(t)
		peers[i] = nil
	}
	for i := range peers {
		start(i)
		alt := candidates[1-i/2]
		alt.Op = "approve"
		peers[i].send(t, alt)
	}
	votes := map[int]wireEnvelope{}
	last := map[int]wireEnvelope{}
	winner := ""
	restarted := false
	deadline := time.Now().Add(25 * time.Second)
	for len(votes) != 4 && time.Now().Before(deadline) {
		for i, p := range peers {
			select {
			case b, ok := <-p.events:
				if !ok {
					t.Fatalf("%s stopped", names[i])
				}
				var e peerEvent
				if err := json.Unmarshal(b, &e); err != nil {
					t.Fatal(err)
				}
				if e.Event != "envelope" {
					t.Fatalf("unexpected signer event %s", b)
				}
				last[i] = e.Envelope
				for j, other := range peers {
					if i != j {
						other.send(t, peerInput{Op: "deliver", Envelope: e.Envelope})
					}
				}
				if e.Phase == "externalize" {
					msg, err := trust.openApproved(e.Envelope, h, map[string]bool{candidates[0].Value: true, candidates[1].Value: true})
					if err != nil {
						t.Fatal(err)
					}
					v := msg.T.(*scp.ExtTopic).C.X.String()
					if winner != "" && winner != v {
						t.Fatal("conflicting externalizations")
					}
					winner = v
					votes[i] = e.Envelope
				}
				if !restarted && e.Phase == "confirm" {
					p.close(t)
					peers[i] = nil
					start(i)
					for j, env := range last {
						if j != i {
							peers[i].send(t, peerInput{Op: "deliver", Envelope: env})
						}
					}
					restarted = true
				}
			default:
			}
		}
		time.Sleep(time.Millisecond)
	}
	if !restarted || len(votes) != 4 {
		t.Fatalf("after restart=%v, %d validators externalized", restarted, len(votes))
	}
	cert := handoffCertificate{Slot: h, Value: winner}
	for i := 0; i < 3; i++ {
		cert.Envelopes = append(cert.Envelopes, votes[i])
	}
	for i, p := range peers {
		p.send(t, peerInput{Op: "advance", Certificate: cert})
		for {
			e := p.next(t)
			if e.Event == "envelope" {
				continue
			}
			if e.Event != "advanced" || e.Head != winner {
				t.Fatalf("failed to advance %s: %s", names[i], e.Event)
			}
			break
		}
		p.close(t)
		peers[i] = startTestHandoff(t, dir, names[i])
		if e := peers[i].next(t); e.Height != h || e.Head != winner {
			t.Fatal("restored incorrect finalized head")
		}
	}
}
