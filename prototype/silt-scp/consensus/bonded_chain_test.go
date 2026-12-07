// Private chain experiment. Blocks carry signed bond and attendance operations.
// Finality comes from SCP ballots over the block hash using the parent's roster.
package main

import (
	"bytes"
	"crypto/mldsa"
	"crypto/rand"
	"encoding/json"
	"maps"
	"os"
	"path/filepath"
	"slices"

	"testing"
	"time"

	"github.com/bobg/scp"
)

func certifyBondBlock(t *testing.T, trust *handoffTrust, b bondBlock, keys map[scp.NodeID]*mldsa.PrivateKey, offline, target scp.NodeID, archive string) handoffCertificate {
	t.Helper()
	// Three always-online hosts and a fourth host dedicated to the returning key.
	group := make([]map[scp.NodeID][]byte, 4)
	for i := range group {
		group[i] = map[scp.NodeID][]byte{}
	}
	live := 0
	for i, id := range trust.ids {
		if id == offline {
			continue
		}
		g := i % 3
		if id == target {
			g = 3
		}
		group[g][id] = keys[id].Bytes()
		live++
	}
	var hosts []*bondHostPipe
	for _, seeds := range group {
		if len(seeds) == 0 {
			continue
		}
		p := startBondHost(t, hostStart{archive, trust.Genesis, b, seeds})
		hosts = append(hosts, p)
		defer func() {
			p.in.Close()
			if err := p.cmd.Wait(); err != nil {
				t.Error(err)
			}
		}()
	}
	value := blockDigest(b)
	cert := handoffCertificate{Slot: b.Height, Value: value}
	seen := map[scp.NodeID]bool{}
	var batch []wireEnvelope
	for deadline := time.Now().Add(60 * time.Second); len(cert.Envelopes) < live; {
		if time.Now().After(deadline) {
			t.Fatalf("height %d: %d/%d final votes", b.Height, len(seen), live)
		}
		var next []wireEnvelope
		for _, p := range hosts {
			if err := p.write.Encode(batch); err != nil {
				t.Fatal(err)
			}
			var result []wireEnvelope
			if err := p.read.Decode(&result); err != nil {
				t.Fatal(err)
			}
			next = append(next, result...)
		}
		for _, env := range next {
			m, err := trust.open(env, b.Height, value)
			if err != nil {
				t.Fatal(err)
			}
			if _, ok := m.T.(*scp.ExtTopic); ok && !seen[m.V] {
				cert.Envelopes = append(cert.Envelopes, env)
				seen[m.V] = true
			}
		}
		batch = next
		if len(batch) == 0 {
			time.Sleep(time.Millisecond)
		}
	}
	return cert
}

func TestPrivateBondChainLifecycle(t *testing.T) {
	oldNom, oldUpdate := scp.NomRoundInterval, scp.DeferredUpdateInterval
	scp.NomRoundInterval, scp.DeferredUpdateInterval = 100*time.Millisecond, 2*time.Second
	defer func() { scp.NomRoundInterval, scp.DeferredUpdateInterval = oldNom, oldUpdate }()
	keys := map[scp.NodeID]*mldsa.PrivateKey{}
	c := privateBondChain{Accounts: map[scp.NodeID]bondAccount{}, Keys: map[scp.NodeID][]byte{}}
	var ids []scp.NodeID
	for i := 0; i < 100; i++ {
		k, err := mldsa.GenerateKey(mldsa.MLDSA65())
		if err != nil {
			t.Fatal(err)
		}
		id := accountID(k.PublicKey().Bytes())
		ids = append(ids, id)
		keys[id] = k

		c.Accounts[id] = bondAccount{Free: experimentBond}
	}
	slices.Sort(ids)
	founder := ids[0]
	c.Keys[founder] = keys[founder].PublicKey().Bytes()
	target := ids[len(ids)-1]
	c.Accounts[founder] = bondAccount{Bonded: true}
	c.Genesis = blockDigest([]any{"bond-lab-v1", c.Accounts, c.Keys})
	c.Head = c.Genesis
	var chain bytes.Buffer
	archive := json.NewEncoder(&chain)
	if err := archive.Encode(c); err != nil {
		t.Fatal(err)
	}
	archivePath := filepath.Join(t.TempDir(), "finalized.ndjson")
	observer := c
	for height := 1; height <= 5; height++ {
		b := bondBlock{Height: height, Parent: c.Head}
		var offline scp.NodeID
		if height == 3 {
			offline = target
		}
		for _, id := range ids {
			if id == offline {
				continue
			}
			kind := "attend"
			if !c.Accounts[id].Bonded {
				kind = "bond"
			}
			sig, err := keys[id].Sign(rand.Reader, opBytes(c, id, kind), &mldsa.Options{Context: operationDomain})
			if err != nil {
				t.Fatal(err)
			}
			op := bondOp{ID: id, Kind: kind, Sig: sig}
			if kind == "bond" {
				op.Public = keys[id].PublicKey().Bytes()
			}
			b.Ops = append(b.Ops, op)
		}
		next, err := c.execute(b)
		if err != nil {
			t.Fatal(err)
		}
		trust, err := c.roster()
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(archivePath, chain.Bytes(), 0600); err != nil {
			t.Fatal(err)
		}
		cert := certifyBondBlock(t, trust, b, keys, offline, target, archivePath)
		record := certifiedBondBlock{b, cert}
		if height == 2 {
			truncated := record
			truncated.Certificate.Envelopes = cert.Envelopes[:trust.Threshold-1]
			if _, err := observer.importBlock(truncated); err == nil {
				t.Fatal("accepted only 66 of the required 67 votes")
			}
			duplicate := record
			duplicate.Certificate.Envelopes = slices.Clone(cert.Envelopes[:trust.Threshold])
			duplicate.Certificate.Envelopes[1] = duplicate.Certificate.Envelopes[0]
			if _, err := observer.importBlock(duplicate); err == nil {
				t.Fatal("counted one key twice")
			}
			enough := record
			enough.Certificate.Envelopes = cert.Envelopes[:trust.Threshold]
			if _, err := observer.importBlock(enough); err != nil {
				t.Fatalf("rejected exact quorum: %v", err)
			}
		}
		if err := archive.Encode(record); err != nil {
			t.Fatal(err)
		}
		// On return, restart from the pinned genesis and import every missed block.
		if height == 4 {
			observer, err = replayBondChain(bytes.NewReader(chain.Bytes()), c.Genesis)
		} else {
			observer, err = observer.importBlock(record)
		}
		if err != nil || !maps.Equal(observer.Accounts, next.Accounts) || observer.Head != next.Head {
			t.Fatalf("observer diverged: %v", err)
		}
		votes := false
		for _, env := range cert.Envelopes {
			var sender struct{ Sender scp.NodeID }
			if err := json.Unmarshal(env.Statement, &sender); err != nil {
				t.Fatal(err)
			}
			if sender.Sender == target {
				votes = true
			}
		}
		a := next.Accounts[target]
		prior := c.Accounts[target]
		expectedSize := []int{1, 100, 100, 99, 100}[height-1]
		if len(trust.ids) != expectedSize || !a.Bonded || votes != (height == 2 || height == 5) {
			t.Fatal("incorrect lifecycle")
		}
		if (height == 1 && a.Free != 0) || (height == 3 && a.Free != prior.Free) || (height != 1 && height != 3 && a.Free <= prior.Free) {
			t.Fatal("incorrect payout")
		}
		t.Logf("height=%d roster=%d votes=%d required=%d targetVoted=%t freeGrains=%d lockedSILT=10", height, len(trust.ids), len(cert.Envelopes), trust.Threshold, votes, a.Free)
		c = next
	}
	if path := os.Getenv("SILT_PRIVATE_BOND_ARCHIVE"); path != "" {
		if err := os.WriteFile(path, chain.Bytes(), 0600); err != nil {
			t.Fatal(err)
		}
		t.Logf("archive genesis=%s tip=%s", c.Genesis, c.Head)
	}
}
