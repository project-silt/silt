package main

import (
	"bufio"
	"bytes"
	"crypto/aes"
	"crypto/cipher"
	"crypto/mldsa"
	"crypto/pbkdf2"
	"crypto/rand"
	"crypto/sha256"
	"crypto/sha512"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strconv"

	"github.com/bobg/scp"
)

// SILTML31 is the wallet's authenticated native key format (wallet/src/keys.rs).
func unlockValidator(path, password string) (*mldsa.PrivateKey, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	b, err := io.ReadAll(io.LimitReader(file, 117))
	if err != nil || len(b) != 116 || string(b[:8]) != "SILTML31" || password == "" {
		return nil, errors.New("expected an encrypted native wallet")
	}
	derived, err := pbkdf2.Key(sha256.New, password, b[40:56], 600000, 32)
	if err != nil {
		return nil, err
	}
	defer clear(derived)
	block, err := aes.NewCipher(derived)
	if err != nil {
		return nil, err
	}
	g, err := cipher.NewGCM(block)
	if err != nil {
		return nil, err
	}
	seed, err := g.Open(nil, b[56:68], b[68:], b[:40])
	if err != nil {
		return nil, errors.New("could not unlock validator wallet")
	}
	defer clear(seed)
	key, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
	if err != nil {
		return nil, err
	}
	if !bytes.Equal(b[8:40], validatorID(key.PublicKey().Bytes())) {
		return nil, errors.New("validator wallet account mismatch")
	}
	return key, nil
}
func validatorID(pk []byte) []byte {
	h := sha512.New384()
	h.Write([]byte("silt-ml-dsa-65-account-v9\x00"))
	h.Write(pk)
	return h.Sum(nil)[:32]
}

func encryptedValidator(path string) error {
	input := bufio.NewReaderSize(os.Stdin, 1<<20)
	line, err := input.ReadSlice('\n')
	if err != nil {
		return err
	}
	var start struct {
		Password, State string
		Height          uint32
		Anchor          handoffAnchor
		Attendance      bool
	}
	if err = json.Unmarshal(line, &start); err != nil {
		return err
	}
	clear(line)
	key, err := unlockValidator(path, start.Password)
	start.Password = ""
	if err != nil {
		return err
	}
	if start.Height <= terminalHeight || !validDigest(start.Anchor.Genesis) || !validDigest(start.Anchor.Terminal) {
		return errors.New("invalid consensus parent")
	}
	raw := key.PublicKey().Bytes()
	if start.Attendance {
		genesis, _ := hex.DecodeString(start.Anchor.Genesis)
		parent, _ := hex.DecodeString(start.Anchor.Terminal)
		msg := append(binary.LittleEndian.AppendUint32(genesis, start.Height-1), parent...)
		sig, err := key.Sign(rand.Reader, msg, &mldsa.Options{Context: "silt-scp/parent-attendance/v1"})
		if err != nil {
			return err
		}
		return json.NewEncoder(os.Stdout).Encode(map[string][]byte{"pk": raw, "sig": sig})
	}
	t, err := makeBoundedTrust(start.Anchor, 128)
	if err != nil {
		return err
	}
	if t.next != nil || t.Threshold != 2*len(t.ids)/3+1 || start.State == "" {
		return errors.New("invalid bonded quorum")
	}
	id := scp.NodeID(hex.EncodeToString(validatorID(raw)))
	if start.Height == terminalHeight+1 {
		id = "founder"
		if len(t.ids) != 1 {
			return errors.New("invalid bootstrap roster")
		}
	}
	if !bytes.Equal(t.PublicKeys[id], raw) {
		return errors.New("key is outside finalized roster")
	}
	// The directory name deliberately excludes the parent and roster. A
	// competing parent at this height hits the existing journal binding.
	dir := filepath.Join(start.State, start.Anchor.Genesis, hex.EncodeToString(validatorID(raw)), strconv.FormatUint(uint64(start.Height), 10))
	if err = os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	return serveRosterSlot(t, id, key, filepath.Join(dir, "slot.json"), dir, "", int(start.Height)-1, input, os.Stdout)
}

// retainedValues authenticates a previously advertised slot statement before the
// launcher re-executes a retained proposal for a still-unfinalized height.
func retainedValues() error {
	var input struct {
		Anchor   handoffAnchor
		Height   int
		Envelope wireEnvelope
	}
	if err := json.NewDecoder(io.LimitReader(os.Stdin, 1<<20)).Decode(&input); err != nil {
		return err
	}
	trust, err := makeBoundedTrust(input.Anchor, 128)
	if err != nil {
		return err
	}
	if input.Height <= terminalHeight || trust.next != nil || trust.Threshold != 2*len(trust.ids)/3+1 {
		return errors.New("invalid retained vote quorum")
	}
	var msg struct {
		Topic struct {
			X, Y        []string
			B, P, PP, C wireBallot
		}
	}
	if err := json.Unmarshal(input.Envelope.Statement, &msg); err != nil {
		return err
	}
	candidates := append(msg.Topic.X, msg.Topic.Y...)
	for _, b := range []wireBallot{msg.Topic.B, msg.Topic.P, msg.Topic.PP, msg.Topic.C} {
		if b.X != nil {
			candidates = append(candidates, *b.X)
		}
	}
	allowed := make(map[string]bool)
	for _, value := range candidates {
		if !validDigest(value) {
			return errors.New("invalid retained candidate digest")
		}
		allowed[value] = true
	}
	if len(allowed) == 0 || len(allowed) > 16 {
		return errors.New("invalid retained candidates")
	}
	if _, err := trust.openApproved(input.Envelope, input.Height, allowed); err != nil {
		return err
	}
	return json.NewEncoder(os.Stdout).Encode(allowed)
}
