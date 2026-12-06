package main

import (
	"errors"

	"github.com/bobg/scp"
)

// Count only authenticated externalizations for the value this signer itself
// externalized. Iterate the canonical roster so each issuer occurs at most once.
func (slot *slotJournal) certificate(t *handoffTrust, height int, self scp.NodeID) (*handoffCertificate, error) {
	if slot.Last == nil {
		return nil, nil
	}
	local, err := t.openApproved(*slot.Last, height, slot.Approved)
	if err != nil || local.V != self {
		return nil, errors.New("invalid local vote in certificate journal")
	}
	chosen, ok := local.T.(*scp.ExtTopic)
	if !ok {
		return nil, nil
	}
	value := chosen.C.X.String()
	c := handoffCertificate{Slot: height, Value: value}
	for _, voter := range t.ids {
		env, ok := slot.PeerFinal[voter]
		if voter == self {
			env, ok = *slot.Last, true
		}
		if !ok {
			continue
		}
		msg, err := t.openApproved(env, height, slot.Approved)
		if err != nil || msg.V != voter {
			return nil, errors.New("invalid peer vote in certificate journal")
		}
		ext, ok := msg.T.(*scp.ExtTopic)
		if !ok {
			return nil, errors.New("expected an externalization")
		}
		if ext.C.X.String() == value {
			c.Envelopes = append(c.Envelopes, env)
			if len(c.Envelopes) == t.Threshold {
				return &c, nil
			}
		}
	}
	return nil, nil
}
