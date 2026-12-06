package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"syscall"

	"github.com/bobg/scp"
)

// New locks have a recognizable, fully written value even if the process dies
// before creating its first journal. Older versions created an empty lock.
const preparingJournal = "silt-scp/journal-lock/v1\n"

type journalBinding struct {
	Session  string     `json:"session"`
	Identity scp.NodeID `json:"id"`
	File     string     `json:"file"`
}

// Publish all bytes at once. Simultaneous initializers never replace a winner.
func createMarker(path string, data []byte) error {
	dir := filepath.Dir(path)
	f, err := os.CreateTemp(dir, ".scp-provision-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(data); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if err = os.Link(f.Name(), path); err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	parent, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer parent.Close()
	return parent.Sync()
}

func openJournal(path string, plan *handoffTrust, id scp.NodeID, pub []byte) (*os.File, signerState, error) {
	var empty signerState
	if path == "" {
		return nil, empty, errors.New("private signer state path required")
	}
	lockPath := path + ".lock"
	if _, err := os.Stat(lockPath); errors.Is(err, os.ErrNotExist) {
		if err = createMarker(lockPath, []byte(preparingJournal)); err != nil {
			return nil, empty, err
		}
	} else if err != nil {
		return nil, empty, err
	}
	lock, err := os.OpenFile(lockPath, os.O_RDWR, 0600)
	if err != nil {
		return nil, empty, err
	}
	ok := false
	defer func() {
		if !ok {
			lock.Close()
		}
	}()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return nil, empty, errors.New("another signer holds this state lock")
	}

	digest := sha256.Sum256(pub)
	ownerPath := filepath.Join(filepath.Dir(path), ".silt-scp-"+hex.EncodeToString(digest[:])+".journal")
	expected := journalBinding{plan.session, id, filepath.Base(path)}
	readOwner := func() (bool, error) {
		raw, err := os.ReadFile(ownerPath)
		if errors.Is(err, os.ErrNotExist) {
			return false, nil
		}
		if err != nil {
			return false, err
		}
		var claimed journalBinding
		if err = json.Unmarshal(raw, &claimed); err != nil || claimed != expected {
			return true, errors.New("key already bound to another journal or session in this directory")
		}
		return true, nil
	}
	bound, err := readOwner()
	if err != nil {
		return nil, empty, err
	}
	if _, err = os.Stat(path); errors.Is(err, os.ErrNotExist) {
		raw, e := os.ReadFile(lockPath)
		if e != nil {
			return nil, empty, e
		}
		if bound || !bytes.Equal(raw, []byte(preparingJournal)) {
			return nil, empty, errors.New("initialized or legacy signer journal is missing; restore its trusted state")
		}
	} else if err != nil {
		return nil, empty, err
	}

	state, err := loadSigner(path, plan, id)
	if err != nil {
		return nil, empty, err
	}
	if !bound {
		raw, err := json.Marshal(expected)
		if err != nil {
			return nil, empty, err
		}
		if err = createMarker(ownerPath, raw); err != nil {
			return nil, empty, err
		}
		// A second initializer could have used another filename in this directory.
		if found, err := readOwner(); err != nil || !found {
			if err == nil {
				err = errors.New("journal binding disappeared during initialization")
			}
			return nil, empty, err
		}
	}
	ok = true
	return lock, state, nil
}
