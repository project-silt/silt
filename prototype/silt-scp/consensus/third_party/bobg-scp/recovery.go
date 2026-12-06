// Local durable state for the private Silt signer. Encoding is private to the
// process. Only the separately authenticated SCP envelope goes over the wire.
package scp

import (
	"bytes"
	"crypto/sha256"
	"encoding/gob"
	"errors"
	"time"
)

type savedSlot struct {
	ID                      SlotID
	Node                    NodeID
	Phase                   Phase
	Messages                map[NodeID]*Msg
	Last                    *Msg
	Time                    time.Time
	X, Y, Z                 ValueSet
	Priority                NodeIDSet
	Round                   int
	B, P, PP, C, H          Ballot
	RoundTimer, UpdateTimer bool
}

func init() {
	gob.Register(&NomTopic{})
	gob.Register(&NomPrepTopic{})
	gob.Register(&PrepTopic{})
	gob.Register(&CommitTopic{})
	gob.Register(&ExtTopic{})
}

// SaveSlot is called synchronously by OnEmit, before publishing the statement.
func SaveSlot(s *Slot, msg *Msg) ([]byte, error) {
	v := savedSlot{ID: msg.I, Node: msg.V, Phase: PhExt, Last: msg}
	if s != nil {
		v.Phase, v.Messages, v.Time = s.Ph, s.M, s.T
		v.X, v.Y, v.Z = s.X, s.Y, s.Z
		v.Priority, v.Round = s.maxPriPeers, s.lastRound
		v.B, v.P, v.PP, v.C, v.H = s.B, s.P, s.PP, s.C, s.H
		v.RoundTimer, v.UpdateTimer = s.nextRoundTimer != nil, s.Upd != nil
	}
	var buf bytes.Buffer
	if err := gob.NewEncoder(&buf).Encode(v); err != nil {
		return nil, err
	}
	data := buf.Bytes()
	sum := sha256.Sum256(data)
	return append(sum[:], data...), nil
}

// RestoreSlot runs before Run and before the caller can publish another vote.
func (n *Node) RestoreSlot(id SlotID, data []byte) (*Msg, error) {
	if len(data) < sha256.Size {
		return nil, errors.New("short SCP snapshot")
	}
	sum := sha256.Sum256(data[sha256.Size:])
	if !bytes.Equal(data[:sha256.Size], sum[:]) {
		return nil, errors.New("corrupt SCP snapshot")
	}
	var v savedSlot
	if err := gob.NewDecoder(bytes.NewReader(data[sha256.Size:])).Decode(&v); err != nil {
		return nil, err
	}
	if v.ID != id || v.Node != n.ID || v.Last == nil || v.Last.V != n.ID || v.Last.I != id ||
		v.Phase < PhNom || v.Phase > PhExt {
		return nil, errors.New("wrong SCP slot snapshot")
	}
	if v.Phase == PhExt {
		t, ok := v.Last.T.(*ExtTopic)
		if !ok {
			return nil, errors.New("invalid externalized snapshot")
		}
		n.ext[id] = t
		return v.Last, nil
	}
	if v.Messages == nil || v.Round < 1 || v.Time.IsZero() {
		return nil, errors.New("incomplete SCP snapshot")
	}
	s := &Slot{ID: id, V: n, Ph: v.Phase, M: v.Messages, sent: v.Last, T: v.Time,
		X: v.X, Y: v.Y, Z: v.Z, maxPriPeers: v.Priority, lastRound: v.Round,
		B: v.B, P: v.P, PP: v.PP, C: v.C, H: v.H}
	n.pending[id] = s
	if v.RoundTimer {
		s.scheduleRound()
	}
	if v.UpdateTimer {
		s.maybeScheduleUpd()
	}
	return v.Last, nil
}
