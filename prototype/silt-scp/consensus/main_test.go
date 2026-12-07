package main

import (
	"crypto/mldsa"
	"fmt"
	"io"
	"log"
	"os"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/bobg/scp"
)

func TestMain(m *testing.M) {
	log.SetOutput(io.Discard)
	scp.NomRoundInterval = 20 * time.Millisecond
	scp.DeferredUpdateInterval = 100 * time.Millisecond
	os.Exit(m.Run())
}

func TestEnvelopeBindsStatementAndSender(t *testing.T) {
	var id scp.NodeID = "v1"
	key, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		t.Fatal(err)
	}
	second, err := mldsa.GenerateKey(mldsa.MLDSA65())
	if err != nil {
		t.Fatal(err)
	}
	public := map[scp.NodeID]*mldsa.PublicKey{id: key.PublicKey(), "v2": second.PublicKey()}
	fresh := func() (*envelope, *scp.Msg) {
		m := scp.NewMsg(id, 1, scp.QSet{T: 1, M: []scp.QSetMember{{N: &id}}}, &scp.NomTopic{X: scp.ValueSet{digest(fmt.Sprintf("%064x", 1))}})
		e, err := seal("session-1", id, key, m)
		if err != nil {
			t.Fatal(err)
		}
		return e, m
	}
	e, m := fresh()
	if err := verify("session-1", public, e); err != nil {
		t.Fatal(err)
	}
	if err := verify("session-2", public, e); err == nil {
		t.Fatal("accepted previous-session envelope")
	}
	if _, err := seal("session-1", "v2", second, m); err == nil {
		t.Fatal("signed a mismatched sender")
	}
	for name, mutate := range map[string]func(*envelope){
		"slot":           func(e *envelope) { e.I++ },
		"claimed signer": func(e *envelope) { e.V = "v2" },
		"signature":      func(e *envelope) { e.signature[0] ^= 1 },
		"quorum":         func(e *envelope) { e.Q.T++ },
		"phase":          func(e *envelope) { e.T = &scp.ExtTopic{} },
		"value":          func(e *envelope) { e.T.(*scp.NomTopic).X[0] = digest(fmt.Sprintf("%064x", 2)) },
	} {
		t.Run(name, func(t *testing.T) {
			e, _ := fresh()
			mutate(e)
			if err := verify("session-1", public, e); err == nil {
				t.Fatal("accepted altered envelope")
			}
		})
	}
}

func TestFounderLossQuorumLossAndRecovery(t *testing.T) {
	n := newNetwork()
	for _, test := range []struct {
		height int
		absent []string
		closed int
	}{
		{1, nil, 7}, {2, []string{"founder"}, 6}, {3, []string{"founder", "v1", "v2"}, 0},
		{3, []string{"founder", "v1", "v2", "v3"}, 0}, {3, []string{"founder", "v1"}, 5}, {4, nil, 7},
	} {
		r := request{Height: test.height, Parent: fmt.Sprintf("%064x", test.height-1), Value: fmt.Sprintf("%064x", test.height), Offline: test.absent}
		timeout := 4 * time.Second
		if test.closed == 0 {
			timeout = 300 * time.Millisecond
		}
		got, err := n.slot(r, timeout)
		if err != nil {
			t.Fatal(err)
		}
		if len(got.ExternalizedBy) != test.closed || got.VerifiedDeliveries == 0 {
			t.Fatalf("unexpected result: %+v", got)
		}
		if test.closed == 0 {
			if got.Status != "stalled" || n.height != test.height-1 {
				t.Fatalf("advanced without quorum: %+v", got)
			}
		} else if got.Status != "externalized" || n.head != r.Value || got.Messages["confirm"] == 0 {
			t.Fatalf("missing consensus: %+v", got)
		}
	}
}

func TestDissentingNomination(t *testing.T) {
	full, omitted := strings.Repeat("b", 64), strings.Repeat("a", 64)
	n := newNetwork()
	r := request{
		Height: 1, Parent: n.head, Value: full,
		Nominations: map[scp.NodeID]string{"founder": omitted},
		Admissible:  map[scp.NodeID][]string{"founder": {omitted}},
	}
	// Four full-candidate supporters and one censor cannot settle either value.
	r.Offline = []string{"v5", "v6"}
	got, err := n.slot(r, 250*time.Millisecond)
	if err != nil || got.Status != "stalled" || len(got.ExternalizedBy) != 0 {
		t.Fatalf("without a quorum: %+v, %v", got, err)
	}
	// No switch to a different validity policy on retry. Then restore the honest peers.
	changed := r
	changed.Admissible = map[scp.NodeID][]string{"founder": {omitted, full}}
	if _, err := n.slot(changed, time.Second); err == nil {
		t.Fatal("changed a pending slot's local admissibility rules")
	}
	r.Offline = nil
	got, err = n.slot(r, 4*time.Second)
	if err != nil || got.Status != "externalized" || got.Value != full || len(got.ExternalizedBy) != 6 || got.Messages["confirm"] == 0 {
		t.Fatalf("after quorum returned: %+v, %v", got, err)
	}
	if !slices.Contains(got.SignedNominations["founder"], omitted) || slices.Contains(got.ExternalizedBy, "founder") {
		t.Fatalf("missing dissent: %+v", got)
	}
	for _, id := range identities[1:] {
		if got.Rejected[id] == 0 || slices.Contains(got.SignedNominations[id], omitted) {
			t.Fatalf("peer %s failed to reject omitted receipt: %+v", id, got)
		}
	}
}

func TestWinnerCanDifferFromDefaultNomination(t *testing.T) {
	n := newNetwork()
	full, omitted := strings.Repeat("2", 64), strings.Repeat("1", 64)
	r := request{Height: 1, Parent: n.head, Value: omitted,
		Nominations: map[scp.NodeID]string{}, Admissible: map[scp.NodeID][]string{}}
	for _, id := range identities[1:] {
		r.Nominations[id], r.Admissible[id] = full, []string{full}
	}
	got, err := n.slot(r, 4*time.Second)
	if err != nil || got.Status != "externalized" || got.Value != full || n.head != full {
		t.Fatalf("winner was not selected by actual externalizations: %+v, %v", got, err)
	}
}

func TestRejectsInvalidValueInEachSCPPhase(t *testing.T) {
	full, omitted := digest(strings.Repeat("c", 64)), digest(strings.Repeat("a", 64))
	p := candidatePolicy{allowed: map[scp.NodeID]map[string]bool{"v2": {full.String(): true}}}
	bad := scp.Ballot{N: 1, X: omitted}
	for _, topic := range []scp.Topic{
		&scp.NomTopic{Y: scp.ValueSet{omitted}},
		&scp.NomPrepTopic{NomTopic: scp.NomTopic{X: scp.ValueSet{full}}, PrepTopic: scp.PrepTopic{B: bad}},
		&scp.PrepTopic{P: bad}, &scp.PrepTopic{PP: bad},
		&scp.CommitTopic{B: bad}, &scp.ExtTopic{C: bad},
	} {
		if p.accepts("v2", topic) {
			t.Fatalf("accepted %T with invalid value", topic)
		}
	}
}
