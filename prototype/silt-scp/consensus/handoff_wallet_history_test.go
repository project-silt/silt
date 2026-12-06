package main

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/bobg/scp"
	"golang.org/x/crypto/blake2b"
)

// Cross-language regression for a header segment longer than the bounded
// single-witness format. The Go signer and the Rust wallet hash independently.
func TestLongNativeWalletHistory(t *testing.T) {
	wallet := os.Getenv("SILT_PROOF_WALLET")
	if wallet == "" {
		t.Skip("set SILT_PROOF_WALLET to the private native wallet")
	}
	dir := t.TempDir()
	trust, keys := fixtureAnchor(t, dir, []string{"founder"}, 1)
	parent := trust.Terminal
	const target = terminalHeight + 2052
	zero := strings.Repeat("00", 32)
	var stream bytes.Buffer
	for h := terminalHeight + 1; h <= target; h++ {
		encoded, _ := hex.DecodeString(parent)
		encoded = binary.LittleEndian.AppendUint32(encoded, uint32(h)<<2|2)
		encoded = append(encoded, make([]byte, 64)...)
		slot := binary.LittleEndian.AppendUint64([]byte{6, 'S', 'S', 'C', 'P', 32}, uint64(h))
		encoded = append(append(encoded, 4), slot...)
		hash := blake2b.Sum256(encoded)
		record := map[string]any{"header": map[string]any{
			"number": fmt.Sprintf("0x%x", h), "parentHash": "0x" + parent,
			"stateRoot": "0x" + zero, "extrinsicsRoot": "0x" + zero,
			"digest": map[string]any{"logs": []string{"0x" + hex.EncodeToString(slot)}},
		}}
		parent = hex.EncodeToString(hash[:])
		if h == target {
			topic := &scp.ExtTopic{C: scp.Ballot{N: 1, X: digest(parent)}, HN: 1}
			env, err := trust.sign(keys["founder"], "founder", scp.NewMsg("founder", scp.SlotID(h), trust.quorum("founder"), topic))
			if err != nil {
				t.Fatal(err)
			}
			record["certificate"] = handoffCertificate{Slot: h, Value: parent, Envelopes: []wireEnvelope{env}}
		}
		if err := json.NewEncoder(&stream).Encode(record); err != nil {
			t.Fatal(err)
		}
	}
	cmd := exec.Command(wallet, "verify-scp-history", filepath.Join(dir, "anchor"), fmt.Sprint(target))
	cmd.Stdin = &stream
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("wallet: %v %s", err, out)
	}
	var got struct {
		HeadersChecked int
		Block          string
	}
	if err := json.Unmarshal(out, &got); err != nil || got.HeadersChecked != 2052 || got.Block != "0x"+parent {
		t.Fatalf("unexpected verified history: %s", out)
	}
}
