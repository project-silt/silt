package main

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"syscall"

	"github.com/bobg/scp"
)

// Write the witness first. A crash between the two atomic renames can only
// leave the witness ahead. It contains the entire recoverable protocol slot.
type signerWitness struct {
	path, journal string
	lock          *os.File
}

func (w signerWitness) save(s *signerState) error {
	if s.Generation == ^uint64(0) {
		return errors.New("signer generation exhausted")
	}
	s.Generation++
	if err := saveSigner(w.path, *s); err != nil {
		return err
	}
	return saveSigner(w.journal, *s)
}

func openWitness(dir, journal string, t *handoffTrust, id scp.NodeID, pub []byte, state *signerState) (*signerWitness, error) {
	return openPinnedWitness(dir, journal, t, id, pub, state, "")
}

func openPinnedWitness(dir, journal string, t *handoffTrust, id scp.NodeID, pub []byte, state *signerState, pin string) (*signerWitness, error) {
	if pin != "" && (dir == "" || !validDigest(pin)) {
		return nil, errors.New("recovery requires a pinned witness volume and identity")
	}
	if dir == "" {
		dir = filepath.Dir(journal)
	}
	hash := sha256.Sum256(pub)
	path := filepath.Join(dir, fmt.Sprintf(".silt-scp-%x.witness", hash))
	lock, err := os.OpenFile(path+".lock", os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	ok := false
	defer func() {
		if !ok {
			lock.Close()
		}
	}()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return nil, errors.New("another signer holds the witness")
	}
	w := &signerWitness{path, journal, lock}
	if _, err = os.Stat(path); errors.Is(err, os.ErrNotExist) {
		if pin != "" || state.Witness != "" || state.Generation != 0 {
			return nil, errors.New("initialized witness missing")
		}
		var token [32]byte
		if _, err = rand.Read(token[:]); err != nil {
			return nil, err
		}
		state.Witness = hex.EncodeToString(token[:])
		if err = w.save(state); err != nil {
			return nil, err
		}
	} else if err != nil {
		return nil, err
	} else {
		trusted, err := loadSigner(path, t, id)
		if err != nil {
			return nil, err
		}
		if !validDigest(trusted.Witness) || trusted.Generation == 0 || (pin != "" && trusted.Witness != pin) ||
			(state.Witness != "" && state.Witness != trusted.Witness) || state.Generation > trusted.Generation ||
			(state.Generation == trusted.Generation && !reflect.DeepEqual(*state, trusted)) {
			return nil, errors.New("journal and witness disagree; recovery requires an independently verified copy")
		}
		if state.Generation < trusted.Generation {
			if err = saveSigner(journal, trusted); err != nil {
				return nil, err
			}
			*state = trusted
		}
	}
	ok = true
	return w, nil
}
