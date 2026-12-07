// Disposable distributed signer for the private SDK integration rehearsal.
// Candidate execution is checked by the SDK before the coordinator submits a hash.
package main

import (
	"context"
	"crypto/mldsa"
	"crypto/rand"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"github.com/bobg/scp"
	"io"
	"os"
	"slices"
	"sync"
	"testing"
	"time"
)

type sdkLabStart struct {
	Anchor  handoffAnchor
	Height  int
	Value   string
	Seeds   map[scp.NodeID][]byte
	GraceMS int
}
type sdkLabStep struct {
	Deliver     []wireEnvelope
	CloseWindow []scp.NodeID
}
type sdkLabResult struct {
	Messages []wireEnvelope
	Window   map[scp.NodeID][]byte
}

func runSDKLabHost(in io.Reader, out io.Writer) error {
	d, e := json.NewDecoder(in), json.NewEncoder(out)
	var start sdkLabStart
	if err := d.Decode(&start); err != nil {
		return err
	}
	trust, err := makeBoundedTrust(start.Anchor, 128)
	if err != nil {
		return err
	}
	if start.Height <= terminalHeight || !validDigest(start.Value) || start.GraceMS < 100 || start.GraceMS > 60000 {
		return fmt.Errorf("invalid private slot")
	}
	slot := scp.SlotID(start.Height)
	keys := map[scp.NodeID]*mldsa.PrivateKey{}
	nodes := map[scp.NodeID]*scp.Node{}
	ch := make(chan *scp.Msg, 8192)
	ctx, cancel := context.WithCancel(context.Background())
	var wg sync.WaitGroup
	defer func() { cancel(); wg.Wait() }()
	for id, seed := range start.Seeds {
		k, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
		if err != nil {
			return err
		}
		if !slices.Equal(k.PublicKey().Bytes(), trust.PublicKeys[id]) {
			return fmt.Errorf("unexpected signer identity")
		}
		keys[id] = k
		prev := map[scp.SlotID]*scp.ExtTopic{slot - 1: {C: scp.Ballot{N: 1, X: digest(start.Anchor.Terminal)}, HN: 1}}
		n := scp.NewUniformNode(id, trust.quorum(id), ch, prev)
		nodes[id] = n
		wg.Add(1)
		go func() { defer wg.Done(); n.Run(ctx) }()
		n.Handle(scp.NewMsg(id, slot, n.Q, &scp.NomTopic{X: scp.ValueSet{digest(start.Value)}}))
	}
	if err = e.Encode("ready"); err != nil {
		return err
	}
	final := map[scp.NodeID]bool{}
	timely := map[scp.NodeID]bool{}
	sent := map[scp.NodeID]bool{}
	var cutoff time.Time
	for {
		var event sdkLabStep
		if err := d.Decode(&event); err == io.EOF {
			return nil
		} else if err != nil {
			return err
		}
		for _, env := range event.Deliver {
			msg, err := trust.open(env, start.Height, start.Value)
			if err != nil {
				return err
			}
			if _, ok := msg.T.(*scp.ExtTopic); ok {
				final[msg.V] = true
				if cutoff.IsZero() || time.Now().Before(cutoff) {
					timely[msg.V] = true
				}
				if cutoff.IsZero() && len(final) >= trust.Threshold {
					cutoff = time.Now().Add(time.Duration(start.GraceMS) * time.Millisecond)
				}
			}
			for id, n := range nodes {
				if id != msg.V || len(trust.ids) == 1 {
					n.Handle(msg)
				}
			}
		}
		result := sdkLabResult{}
		if event.CloseWindow != nil {
			if cutoff.IsZero() || time.Now().Before(cutoff) {
				if err = e.Encode(result); err != nil {
					return err
				}
				continue
			}
			// Every locally observed timely final vote must be present, and every member
			// of the proposed union must have an independently authenticated final vote.
			ids := event.CloseWindow
			if !slices.IsSorted(ids) || len(ids) < trust.Threshold {
				return fmt.Errorf("bad cohort")
			}
			for i, id := range ids {
				if !final[id] || (i > 0 && id == ids[i-1]) {
					return fmt.Errorf("unauthenticated or duplicated final vote")
				}
			}
			for id := range timely {
				if _, ok := slices.BinarySearch(ids, id); !ok {
					return fmt.Errorf("omitted timely final vote")
				}
			}
			for _, id := range ids {
				if !timely[id] {
					return fmt.Errorf("late vote in window")
				}
			}
			count := len(ids)
			var cohort []byte
			if count < 64 {
				cohort = []byte{byte(count * 4)}
			} else {
				cohort = binary.LittleEndian.AppendUint16(nil, uint16(count*4+1))
			}
			for _, id := range ids {
				keyHash := sha512.New384()
				keyHash.Write([]byte("silt-ml-dsa-65-account-v9\x00"))
				keyHash.Write(trust.PublicKeys[id])
				cohort = append(cohort, keyHash.Sum(nil)[:32]...)
			}
			root := sha256.Sum256(cohort)
			msg, _ := hex.DecodeString(trust.Genesis)
			msg = binary.LittleEndian.AppendUint32(msg, uint32(start.Height))
			hash, _ := hex.DecodeString(start.Value)
			msg = append(msg, hash...)
			msg = append(msg, root[:]...)
			result.Window = map[scp.NodeID][]byte{}
			for id, k := range keys {
				sig, err := k.Sign(rand.Reader, msg, &mldsa.Options{Context: "silt-scp/v43-vote-window/v1"})
				if err != nil {
					return err
				}
				result.Window[id] = sig
			}
			return e.Encode(result)
		}
		for range len(ch) {
			m := <-ch
			if sent[m.V] {
				continue
			}
			env, err := trust.sign(keys[m.V], m.V, m)
			if err != nil {
				return err
			}
			result.Messages = append(result.Messages, env)
			if _, ok := m.T.(*scp.ExtTopic); ok {
				sent[m.V] = true
			}
		}
		if err = e.Encode(result); err != nil {
			return err
		}
	}
}

func TestSDKPrivateBondHost(t *testing.T) {
	if os.Getenv("SILT_V43_SIGNER") != "1" {
		t.Skip("disposable SDK signer subprocess")
	}
	scp.NomRoundInterval = 100 * time.Millisecond
	scp.DeferredUpdateInterval = 2 * time.Second
	if value := os.Getenv("SILT_PRIVATE_BALLOT_TIMER"); value != "" {
		delay, err := time.ParseDuration(value)
		if err != nil || delay < time.Second || delay > time.Minute {
			t.Fatal("invalid private ballot timer")
		}
		scp.DeferredUpdateInterval = delay
	}
	if err := runSDKLabHost(os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	os.Exit(0)
}
