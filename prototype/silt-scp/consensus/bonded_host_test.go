// Each private host independently replays finalized blocks and validates the
// next candidate before its keys participate in SCP. Pipes model reliable links.
package main

import (
	"context"
	"crypto/mldsa"
	"encoding/json"
	"fmt"
	"github.com/bobg/scp"
	"io"
	"os"
	"os/exec"
	"sync"
	"testing"
	"time"
)

type hostStart struct {
	Archive, Genesis string
	Block            bondBlock
	Seeds            map[scp.NodeID][]byte
}

func runBondHost(in io.Reader, out io.Writer) error {
	d, e := json.NewDecoder(in), json.NewEncoder(out)
	var start hostStart
	if err := d.Decode(&start); err != nil {
		return err
	}
	f, err := os.Open(start.Archive)
	if err != nil {
		return err
	}
	chain, err := replayBondChain(f, start.Genesis)
	f.Close()
	if err != nil {
		return err
	}
	if _, err = chain.execute(start.Block); err != nil {
		return err
	}
	trust, err := chain.roster()
	if err != nil {
		return err
	}
	h := scp.SlotID(start.Block.Height)
	v := digest(blockDigest(start.Block))
	ctx, cancel := context.WithCancel(context.Background())
	var wg sync.WaitGroup
	defer func() { cancel(); wg.Wait() }()
	nodes := map[scp.NodeID]*scp.Node{}
	keys := map[scp.NodeID]*mldsa.PrivateKey{}
	messages := make(chan *scp.Msg, 16384)
	for id, seed := range start.Seeds {
		key, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
		if err != nil {
			return err
		}
		if accountID(key.PublicKey().Bytes()) != id || trust.keys[id] == nil {
			return fmt.Errorf("key outside roster")
		}
		keys[id] = key
		ext := map[scp.SlotID]*scp.ExtTopic{h - 1: {C: scp.Ballot{N: 1, X: digest(chain.Head)}, HN: 1}}
		n := scp.NewUniformNode(id, trust.quorum(id), messages, ext)
		nodes[id] = n
		wg.Add(1)
		go func() { defer wg.Done(); n.Run(ctx) }()
		n.Handle(scp.NewMsg(id, h, n.Q, &scp.NomTopic{X: scp.ValueSet{v}}))
	}
	if err = e.Encode(chain.Head); err != nil {
		return err
	}
	last := map[scp.NodeID]string{}
	for {
		var batch []wireEnvelope
		err := d.Decode(&batch)
		if err == io.EOF {
			return nil
		}
		if err != nil {
			return err
		}
		for _, env := range batch {
			msg, err := trust.open(env, int(h), string(v))
			if err != nil {
				return err
			}
			for id, n := range nodes {
				if msg.V != id || len(trust.ids) == 1 {
					n.Handle(msg)
				}
			}
		}
		var reply []wireEnvelope
		for range len(messages) {
			m := <-messages
			// Peers may echo their final statement when a lagging ballot arrives.
			// Reuse the already-broadcast final vote instead of flooding the relay.
			if last[m.V] == "externalize" {
				continue
			}
			env, err := trust.sign(keys[m.V], m.V, m)
			if err != nil {
				return err
			}
			last[m.V] = phase(m.T)
			reply = append(reply, env)
		}
		if err = e.Encode(reply); err != nil {
			return err
		}
	}
}

func TestPrivateBondHostProcess(t *testing.T) {
	if os.Getenv("SILT_TEST_BOND_HOST") != "1" {
		t.Skip("child signer process")
	}
	scp.NomRoundInterval = 100 * time.Millisecond
	scp.DeferredUpdateInterval = 2 * time.Second
	if err := runBondHost(os.Stdin, os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	os.Exit(0)
}

type bondHostPipe struct {
	in    io.WriteCloser
	write *json.Encoder
	read  *json.Decoder
	cmd   *exec.Cmd
}

func startBondHost(t *testing.T, start hostStart) *bondHostPipe {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), os.Args[0], "-test.run=^TestPrivateBondHostProcess$")
	cmd.Env = append(os.Environ(), "SILT_TEST_BOND_HOST=1")
	cmd.Stderr = os.Stderr
	in, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	p := &bondHostPipe{in, json.NewEncoder(in), json.NewDecoder(out), cmd}
	if err := p.write.Encode(start); err != nil {
		t.Fatal(err)
	}
	var head string
	if err := p.read.Decode(&head); err != nil || head != start.Block.Parent {
		t.Fatalf("host replay: %s %v", head, err)
	}
	return p
}
