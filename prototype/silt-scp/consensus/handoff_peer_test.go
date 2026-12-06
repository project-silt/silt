package main

import (
	"bytes"
	"crypto/mldsa"
	"encoding/hex"
	"encoding/json"
	"io"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/bobg/scp"
)

type testHandoffPeer struct {
	in     *io.PipeWriter
	events chan json.RawMessage
	done   chan error
}

func startTestHandoff(t *testing.T, dir, name string) *testHandoffPeer {
	t.Helper()
	input, writer := io.Pipe()
	reader, output := io.Pipe()
	peer := &testHandoffPeer{writer, make(chan json.RawMessage, 128), make(chan error, 1)}
	go func() {
		err := serveHandoff(filepath.Join(dir, "anchor"), name, filepath.Join(dir, name+".seed"), filepath.Join(dir, name+".state"), "", input, output)
		input.Close()
		output.Close()
		peer.done <- err
	}()
	go func() {
		defer close(peer.events)
		d := json.NewDecoder(reader)
		for {
			var m json.RawMessage
			if err := d.Decode(&m); err != nil {
				return
			}
			peer.events <- m
		}
	}()
	return peer
}

func (p *testHandoffPeer) send(t *testing.T, input peerInput) {
	t.Helper()
	if err := json.NewEncoder(p.in).Encode(input); err != nil {
		t.Fatal(err)
	}
}

type peerEvent struct {
	Event       string
	Phase       string
	Envelope    wireEnvelope
	Height      int
	Head        string
	Certificate handoffCertificate
}

func TestLocalCertificateSurvivesRestartBeforeAndAfterAdvance(t *testing.T) {
	dir := t.TempDir()
	trust, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	cmd := peerInput{Op: "start", Height: terminalHeight + 1, Parent: trust.Terminal, Value: strings.Repeat("ab", 32), CollectCertificate: true}
	var cert handoffCertificate
	for i := 0; i < 2; i++ {
		p := startTestHandoff(t, dir, "founder")
		if p.next(t).Height != terminalHeight {
			t.Fatal("advanced without import")
		}
		p.send(t, cmd)
		if p.nextControl(t).Event != "started" {
			t.Fatal("expected start")
		}
		event := p.nextControl(t)
		if event.Event != "certificate" || trust.check(event.Certificate, cmd.Height, cmd.Value) != nil {
			t.Fatal("invalid locally assembled certificate")
		}
		if i == 1 {
			if !reflect.DeepEqual(event.Certificate, cert) {
				t.Fatal("recovered different certificate bytes")
			}
			p.send(t, peerInput{Op: "advance", Certificate: cert})
			if p.nextControl(t).Event != "advanced" {
				t.Fatal("did not advance")
			}
		}
		cert = event.Certificate
		p.close(t)
	}
	p := startTestHandoff(t, dir, "founder")
	defer p.close(t)
	e := p.next(t)
	if e.Head != cmd.Value || !reflect.DeepEqual(e.Certificate, cert) {
		t.Fatal("missing durable certificate at restored head")
	}
}

func (p *testHandoffPeer) nextControl(t *testing.T) peerEvent {
	t.Helper()
	for {
		e := p.next(t)
		if e.Event != "envelope" {
			return e
		}
	}
}

func (p *testHandoffPeer) next(t *testing.T) peerEvent {
	t.Helper()
	select {
	case wire, ok := <-p.events:
		if !ok {
			t.Fatal("peer closed unexpectedly")
		}
		var e peerEvent
		if err := json.Unmarshal(wire, &e); err != nil {
			t.Fatal(err)
		}
		return e
	case <-time.After(3 * time.Second):
		t.Fatal("timed out waiting for peer event")
	}
	panic("unreachable")
}
func (p *testHandoffPeer) close(t *testing.T) {
	t.Helper()
	p.in.Close()
	select {
	case err := <-p.done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("signer did not stop")
	}
}

func fixtureAnchor(t *testing.T, dir string, names []string, threshold int) (*handoffTrust, map[string]*mldsa.PrivateKey) {
	t.Helper()
	a := handoffAnchor{Genesis: strings.Repeat("23", 32), Terminal: strings.Repeat("56", 32), Threshold: threshold, PublicKeys: map[scp.NodeID][]byte{}}
	keys := map[string]*mldsa.PrivateKey{}
	for _, name := range names {
		var public bytes.Buffer
		path := filepath.Join(dir, name+".seed")
		if err := newHandoffSeed(path, &public); err != nil {
			t.Fatal(err)
		}
		var result struct{ PublicKey []byte }
		if err := json.Unmarshal(public.Bytes(), &result); err != nil {
			t.Fatal(err)
		}
		a.PublicKeys[scp.NodeID(name)] = result.PublicKey
		text, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		seed, err := hex.DecodeString(strings.TrimSpace(string(text)))
		if err != nil {
			t.Fatal(err)
		}
		key, err := mldsa.NewPrivateKey(mldsa.MLDSA65(), seed)
		if err != nil {
			t.Fatal(err)
		}
		keys[name] = key
	}
	data, err := json.Marshal(a)
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(filepath.Join(dir, "anchor"), data, 0600); err != nil {
		t.Fatal(err)
	}
	trust, err := newTrust(a)
	if err != nil {
		t.Fatal(err)
	}
	return trust, keys
}

func TestSingletonDurableHandoff(t *testing.T) {
	dir := t.TempDir()
	trust, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	value := strings.Repeat("ab", 32)
	start := peerInput{Op: "start", Height: terminalHeight + 1, Parent: trust.Terminal, Value: value}
	p := startTestHandoff(t, dir, "founder")
	if p.next(t).Event != "ready" {
		t.Fatal("expected ready")
	}
	p.send(t, start)
	if p.next(t).Event != "started" {
		t.Fatal("expected start")
	}
	p.close(t) // No certificate was handed back, even if a final vote had already been emitted.
	p = startTestHandoff(t, dir, "founder")
	if p.next(t).Height != terminalHeight {
		t.Fatal("advanced without a certificate")
	}
	conflict := start
	conflict.Value = strings.Repeat("fe", 32)
	p.send(t, conflict)
	if p.next(t).Event != "error" {
		t.Fatal("changed durable candidate")
	}
	p.send(t, start)
	phases := map[string]int{}
	var vote wireEnvelope
	for {
		e := p.next(t)
		if e.Event == "started" {
			continue
		}
		if e.Event != "envelope" {
			t.Fatalf("unexpected %s", e.Event)
		}
		phases[e.Phase]++
		if e.Phase == "externalize" {
			vote = e.Envelope
			break
		}
	}
	for _, phase := range []string{"nominate", "nominate_prepare", "prepare", "confirm", "externalize"} {
		if phases[phase] < 1 {
			t.Fatalf("missing %s", phase)
		}
	}
	cert := handoffCertificate{Slot: start.Height, Value: value, Envelopes: []wireEnvelope{vote}}
	bad := cert
	bad.Envelopes = nil
	p.send(t, peerInput{Op: "advance", Certificate: bad})
	if e := p.nextControl(t); e.Event != "error" {
		t.Fatalf("advanced without a vote: %s %s", e.Event, e.Phase)
	}
	p.send(t, peerInput{Op: "advance", Certificate: cert})
	if p.nextControl(t).Head != value {
		t.Fatal("checkpoint mismatch")
	}
	p.close(t)
	p = startTestHandoff(t, dir, "founder")
	if e := p.next(t); e.Height != start.Height || e.Head != value {
		t.Fatal("durable finalized head mismatch")
	}
	p.send(t, start)
	if p.next(t).Event != "error" {
		t.Fatal("restarted an old slot")
	}
	p.close(t)
}

func TestHandoffRejectsInsufficientVotesAndStalls(t *testing.T) {
	dir := t.TempDir()
	trust, _ := fixtureAnchor(t, dir, []string{"a", "b", "c"}, 2)
	p := startTestHandoff(t, dir, "a")
	if p.next(t).Event != "ready" {
		t.Fatal("expected ready")
	}
	p.send(t, peerInput{Op: "start", Height: terminalHeight + 1, Parent: trust.Terminal, Value: strings.Repeat("ab", 32)})
	timer := time.NewTimer(175 * time.Millisecond)
	defer timer.Stop()
	for {
		select {
		case <-timer.C:
			p.close(t)
			return
		case raw := <-p.events:
			var e peerEvent
			if err := json.Unmarshal(raw, &e); err != nil {
				t.Fatal(err)
			}
			if e.Phase == "externalize" || e.Event == "error" {
				t.Fatalf("subquorum reached %s: %s", e.Phase, e.Event)
			}
		}
	}
}

func TestCorruptSignerStateFailsClosed(t *testing.T) {
	dir := t.TempDir()
	a, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	path := filepath.Join(dir, "state")
	if err := os.WriteFile(path, []byte("{}"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := loadSigner(path, a, "founder"); err == nil {
		t.Fatal("interpreted incomplete state as a fresh signer")
	}
}

func TestScheduledRosterBindsBothGenerations(t *testing.T) {
	home := t.TempDir()
	gen, _ := fixtureAnchor(t, home, []string{"founder"}, 1)
	multiDir := t.TempDir()
	newRoster, _ := fixtureAnchor(t, multiDir, []string{"a", "b", "c", "d"}, 3)
	settings := gen.handoffAnchor
	settings.Successor = &successorRoster{StartHeight: 400002, Threshold: 3, PublicKeys: newRoster.PublicKeys}
	plan, err := newTrust(settings)
	if err != nil {
		t.Fatal(err)
	}
	if plan.at(400001).keys["founder"] == nil || plan.at(400002).keys["founder"] != nil || plan.at(400002).keys["b"] == nil {
		t.Fatal("incorrect scheduled key set")
	}
	original := plan.session
	settings.Successor.StartHeight = 400003
	late, err := newTrust(settings)
	if err != nil {
		t.Fatal(err)
	}
	if original == late.session || late.commitment == plan.commitment {
		t.Fatal("activation height was not committed")
	}
	settings.Successor.StartHeight = 400001
	if _, err = newTrust(settings); err == nil {
		t.Fatal("missing founding slot accepted")
	}
	settings.Successor = nil
	if original == gen.session {
		t.Fatal("static-domain replay allowed")
	}
}

func TestScheduleHeadersAndDuplicateTrustKeys(t *testing.T) {
	raw := []byte(`{"genesis":"a","terminal":"b","threshold":1,"publicKeys":{"a":"x","a":"y"}}`)
	if _, err := decodeAnchor(raw); err == nil {
		t.Fatal("duplicate signer field accepted")
	}
	raw = []byte(`{"successor":{"startHeight":400002,"startHeight":400003}}`)
	if _, err := decodeAnchor(raw); err == nil {
		t.Fatal("duplicate activation height accepted")
	}
	bad := [][]byte{{1}, {1, 0}, {2, 0, 0, 0}, {7, 0, 0, 0, 0, 0}}
	for _, b := range bad {
		buf := b
		if _, err := compactU32(&buf); err == nil {
			t.Fatalf("accepted noncanonical SCALE %x", b)
		}
	}
}

func TestMissingInitializedJournalAndFirstStartRecovery(t *testing.T) {
	dir := t.TempDir()
	a, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	id := scp.NodeID("founder")
	pub := a.PublicKeys[id]
	path := filepath.Join(dir, "founder.state")
	// Crash after the atomic initial lock link but before the genesis journal.
	if err := createMarker(path+".lock", []byte(preparingJournal)); err != nil {
		t.Fatal(err)
	}
	lock, s, err := openJournal(path, a, id, pub)
	if err != nil {
		t.Fatal(err)
	}
	if s.Height != terminalHeight || s.Head != a.Terminal {
		t.Fatal("wrong initial checkpoint")
	}
	if other, _, err := openJournal(path, a, id, pub); err == nil {
		other.Close()
		t.Fatal("concurrent same-path signer accepted")
	}
	s.Pending = strings.Repeat("ab", 32)
	if err = saveSigner(path, s); err != nil {
		t.Fatal(err)
	}
	lock.Close()
	lock, restored, err := openJournal(path, a, id, pub)
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(restored, s) {
		t.Fatal("lost pending vote on restart")
	}
	lock.Close()
	if err = os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if other, _, err := openJournal(path, a, id, pub); err == nil {
		other.Close()
		t.Fatal("silently recreated an initialized journal")
	}
	if _, err = os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("missing journal was replaced")
	}
	if other, _, err := openJournal(filepath.Join(dir, "new-name"), a, id, pub); err == nil {
		other.Close()
		t.Fatal("key authorized new journal filename")
	}
	if err = saveSigner(path, s); err != nil {
		t.Fatal(err)
	}
	lock, restored, err = openJournal(path, a, id, pub)
	if err != nil {
		t.Fatal(err)
	}
	lock.Close()
	if restored.Pending != s.Pending {
		t.Fatal("restored trusted lock missing")
	}
}

func TestLegacyJournalMigration(t *testing.T) {
	dir := t.TempDir()
	a, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	id := scp.NodeID("founder")
	path := filepath.Join(dir, "legacy")
	if err := os.WriteFile(path+".lock", nil, 0600); err != nil {
		t.Fatal(err)
	}
	if lock, _, err := openJournal(path, a, id, a.PublicKeys[id]); err == nil {
		lock.Close()
		t.Fatal("missing legacy state treated as new")
	}
	s := signerState{Session: a.session, Id: id, Height: terminalHeight, Head: a.Terminal, Pending: strings.Repeat("ab", 32)}
	if err := saveSigner(path, s); err != nil {
		t.Fatal(err)
	}
	lock, restored, err := openJournal(path, a, id, a.PublicKeys[id])
	if err != nil {
		t.Fatal(err)
	}
	lock.Close()
	if !reflect.DeepEqual(restored, s) {
		t.Fatal("legacy journal did not preserve pending vote")
	}
}

func TestConcurrentInitializersBindOneFilename(t *testing.T) {
	dir := t.TempDir()
	a, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	id := scp.NodeID("founder")
	start := make(chan struct{})
	result := make(chan bool, 2)
	for _, name := range []string{"one", "two"} {
		go func(path string) {
			<-start
			lock, _, err := openJournal(path, a, id, a.PublicKeys[id])
			if err == nil {
				lock.Close()
			}
			result <- err == nil
		}(filepath.Join(dir, name))
	}
	close(start)
	if (<-result) == (<-result) {
		t.Fatal("exactly one first-time filename must win")
	}
}

func TestRestoringStalePrimaryUsesIndependentWitness(t *testing.T) {
	dir, volume := t.TempDir(), t.TempDir()
	plan, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	id := scp.NodeID("founder")
	path := filepath.Join(dir, "journal")
	s, err := loadSigner(path, plan, id)
	if err != nil {
		t.Fatal(err)
	}
	w, err := openWitness(volume, path, plan, id, plan.PublicKeys[id], &s)
	if err != nil {
		t.Fatal(err)
	}
	earlier := s
	s.Pending = strings.Repeat("12", 32)
	if err = w.save(&s); err != nil {
		t.Fatal(err)
	}
	w.lock.Close()
	if err = saveSigner(path, earlier); err != nil {
		t.Fatal(err)
	}
	w, err = openWitness(volume, path, plan, id, plan.PublicKeys[id], &earlier)
	if err != nil {
		t.Fatal(err)
	}
	if earlier.Generation != s.Generation || earlier.Pending != s.Pending {
		t.Fatal("restored a stale signing decision")
	}
	w.lock.Close()
	if err = os.Remove(w.path); err != nil {
		t.Fatal(err)
	}
	if other, e := openWitness(volume, path, plan, id, plan.PublicKeys[id], &earlier); e == nil {
		other.lock.Close()
		t.Fatal("missing witness recreated")
	}
}

func TestPinnedStandbyRequiresSurvivingExclusiveWitness(t *testing.T) {
	dir, volume := t.TempDir(), t.TempDir()
	plan, _ := fixtureAnchor(t, dir, []string{"founder"}, 1)
	id := scp.NodeID("founder")
	pub := plan.PublicKeys[id]
	path := filepath.Join(dir, "active")
	active, err := loadSigner(path, plan, id)
	if err != nil {
		t.Fatal(err)
	}
	w, err := openWitness(volume, path, plan, id, pub, &active)
	if err != nil {
		t.Fatal(err)
	}
	active.Pending = strings.Repeat("55", 32)
	if err = w.save(&active); err != nil {
		t.Fatal(err)
	}
	newPath := filepath.Join(t.TempDir(), "replacement")
	fresh, err := loadSigner(newPath, plan, id)
	if err != nil {
		t.Fatal(err)
	}
	try := func(dir, pin string) (*signerWitness, error) {
		return openPinnedWitness(dir, newPath, plan, id, pub, &fresh, pin)
	}
	if other, e := try(volume, active.Witness); e == nil {
		other.lock.Close()
		t.Fatal("two active signers")
	}
	w.lock.Close()
	if other, e := try(t.TempDir(), active.Witness); e == nil {
		other.lock.Close()
		t.Fatal("reinitialized a lost witness")
	}
	if other, e := try(volume, strings.Repeat("ac", 32)); e == nil {
		other.lock.Close()
		t.Fatal("used the wrong witness")
	}
	standby, err := try(volume, active.Witness)
	if err != nil {
		t.Fatal(err)
	}
	defer standby.lock.Close()
	if fresh.Pending != active.Pending || fresh.Generation != active.Generation {
		t.Fatal("lost signing commitment")
	}
}
