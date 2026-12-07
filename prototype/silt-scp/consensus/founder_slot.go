// Single-member private bonded-SCP engine. The supervisor journals and executes
// the selected body before asking the engine to vote on it.
package main

import (
	"bytes"
	"context"
	"crypto/mldsa"
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"github.com/bobg/scp"
	"os"
	"os/exec"
	"time"
)

func founderSlot(path string) error {
	var request struct {
		Anchor     handoffAnchor
		Height     int
		Value      string
		Attendance bool
		Wallet     string
		Password   string
		Journal    string
	}
	if err := json.NewDecoder(os.Stdin).Decode(&request); err != nil {
		return err
	}
	t, err := makeBoundedTrust(request.Anchor, 1)
	if err != nil {
		return err
	}
	if request.Height < terminalHeight+1 || !validDigest(request.Value) {
		return fmt.Errorf("invalid private founder height or value")
	}
	id := t.ids[0]
	var key *mldsa.PrivateKey
	if request.Wallet == "" {
		seed, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		key, err = mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
		clear(seed)
		if err != nil {
			return err
		}
		if !bytes.Equal(key.PublicKey().Bytes(), t.PublicKeys[id]) {
			return fmt.Errorf("local signing key differs from finalized roster")
		}
	}
	external := func(statement []byte) (json.RawMessage, error) {
		body := map[string]any{"password": request.Password, "anchor": request.Anchor, "height": request.Height, "value": request.Value, "statement": nil}
		if statement != nil {
			body["statement"] = hex.EncodeToString(statement)
		}
		raw, err := json.Marshal(body)
		if err != nil {
			return nil, err
		}
		cmd := exec.Command(request.Wallet, "scp-sign-encrypted", path, request.Journal)
		cmd.Stdin = bytes.NewReader(raw)
		answer, err := cmd.Output()
		clear(raw)
		if err != nil {
			return nil, fmt.Errorf("encrypted signing refused: %w", err)
		}
		return answer, nil
	}
	if request.Attendance {
		if request.Wallet != "" {
			answer, err := external(nil)
			if err != nil {
				return err
			}
			_, err = os.Stdout.Write(answer)
			return err
		}
		genesis, _ := hex.DecodeString(t.Genesis)
		parent, _ := hex.DecodeString(t.Terminal)
		msg := append(binary.LittleEndian.AppendUint32(genesis, uint32(request.Height-1)), parent...)
		signature, err := key.Sign(rand.Reader, msg, &mldsa.Options{Context: "silt-scp/parent-attendance/v1"})
		if err != nil {
			return err
		}
		return json.NewEncoder(os.Stdout).Encode(map[string][]byte{"pk": t.PublicKeys[id], "sig": signature})
	}
	slot := scp.SlotID(request.Height)
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	out := make(chan *scp.Msg, 16)
	previous := map[scp.SlotID]*scp.ExtTopic{slot - 1: {C: scp.Ballot{N: 1, X: digest(t.Terminal)}, HN: 1}}
	node := scp.NewUniformNode(id, t.quorum(id), out, previous)
	go node.Run(ctx)
	node.Handle(scp.NewMsg(id, slot, node.Q, &scp.NomTopic{X: scp.ValueSet{digest(request.Value)}}))
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case m := <-out:
			if _, ok := m.T.(*scp.ExtTopic); ok {
				var env wireEnvelope
				var err error
				if request.Wallet != "" {
					raw, e := json.Marshal(signedStatement{handoffNetwork, t.session, m.I, id, m.Q, phase(m.T), m.T})
					if e != nil {
						return e
					}
					answer, e := external(raw)
					if e != nil {
						return e
					}
					var result struct {
						Signature []byte `json:"signature"`
					}
					if e = json.Unmarshal(answer, &result); e != nil {
						return e
					}
					env = wireEnvelope{raw, result.Signature}
				} else {
					env, err = t.sign(key, id, m)
				}
				if err != nil {
					return err
				}
				cert := handoffCertificate{Slot: request.Height, Value: request.Value, Envelopes: []wireEnvelope{env}}
				if err := t.check(cert, request.Height, request.Value); err != nil {
					return err
				}
				return json.NewEncoder(os.Stdout).Encode(cert)
			}
			node.Handle(m)
		}
	}
}
