package main

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"testing"
	"time"
)

// Inputs represent a finalized prior-period snapshot. The rehearsal does not
// execute enrollment transfers or set an activity window in the runtime.
type rehearsalAccount struct {
	name     string
	host     string
	locked   int
	attended bool
}

func rehearsalRoster(accounts []rehearsalAccount) []string {
	active := map[string]bool{}
	for _, account := range accounts {
		if account.locked >= 10 && account.attended {
			active[account.name] = true
		}
	}
	var names []string
	for name := range active {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

func TestBondedHostOutages(t *testing.T) {
	for _, tc := range []struct {
		name            string
		hosts           []string
		offline         string
		wantCertificate bool
	}{
		{"laptop_asleep", []string{"droplet", "laptop"}, "laptop", false},
		{"droplet_offline", []string{"droplet", "laptop"}, "droplet", false},
		{"both_online", []string{"droplet", "laptop"}, "", true},
		{"inclusive_two_thirds", []string{"droplet", "laptop", "third"}, "laptop", true},
		{"two_of_three_online", []string{"droplet", "laptop", "third"}, "laptop", false},
		{"four_laptop_asleep", []string{"droplet", "laptop", "third", "fourth"}, "laptop", true},
		{"four_droplet_offline", []string{"droplet", "laptop", "third", "fourth"}, "droplet", true},
		{"two_keys_one_droplet", []string{"droplet", "droplet", "laptop", "third"}, "droplet", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var accounts []rehearsalAccount
			var online []string
			for i, host := range tc.hosts {
				name := fmt.Sprintf("account%d", i)
				accounts = append(accounts, rehearsalAccount{name, host, 10, true})
				if host != tc.offline {
					online = append(online, name)
				}
			}
			accounts = append(accounts, accounts[0], rehearsalAccount{"underfunded", "third", 9, true}, rehearsalAccount{"absent", "fourth", 10, false})
			names := rehearsalRoster(accounts)
			if len(names) != len(tc.hosts) {
				t.Fatal("incorrect eligible roster", names)
			}
			threshold := 2*len(names)/3 + 1
			if tc.name == "inclusive_two_thirds" {
				threshold = (2*len(names) + 2) / 3
			}
			dir := t.TempDir()
			trust, _ := fixtureAnchor(t, dir, names, threshold)
			value := strings.Repeat("ab", 32)
			peers := map[string]*testHandoffPeer{}
			for _, name := range online {
				p := startTestHandoff(t, dir, name)
				defer p.close(t)
				peers[name] = p
				if p.next(t).Event != "ready" {
					t.Fatal("signer failed to start")
				}
				p.send(t, peerInput{Op: "start", Height: terminalHeight + 1, Parent: trust.Terminal, Value: value, CollectCertificate: true})
			}
			limit := 350 * time.Millisecond
			if tc.wantCertificate {
				limit = 8 * time.Second
			}
			for deadline := time.Now().Add(limit); time.Now().Before(deadline); {
				for name, p := range peers {
					select {
					case raw := <-p.events:
						var e peerEvent
						if err := json.Unmarshal(raw, &e); err != nil {
							t.Fatal(err)
						}
						switch e.Event {
						case "error":
							t.Fatal(string(raw))
						case "envelope":
							for other, dest := range peers {
								if other != name {
									dest.send(t, peerInput{Op: "deliver", Envelope: e.Envelope})
								}
							}
						case "certificate":
							if err := trust.check(e.Certificate, terminalHeight+1, value); err != nil {
								t.Fatal(err)
							}
							if !tc.wantCertificate {
								t.Fatal("unexpected valid certificate")
							}
							t.Logf("%d online, %d required: certificate verified", len(online), threshold)
							return
						}
					default:
					}
				}
				time.Sleep(time.Millisecond)
			}
			if tc.wantCertificate {
				t.Fatal("missing certificate")
			}
			t.Logf("%d online, %d required: no certificate", len(online), threshold)
		})
	}
}

func TestLocallyShrinkingBondedQuorum(t *testing.T) {
	// Same original roster, split into two disconnected pairs. Nobody votes twice.
	for _, side := range [][]string{{"a", "b"}, {"c", "d"}} {
		global := 2*4/3 + 1
		local := 2*len(side)/3 + 1
		if len(side) >= global || len(side) < local {
			t.Fatal("unexpected threshold")
		}
		t.Logf("%v can independently approve a different value at local threshold %d; global threshold is %d", side, local, global)
	}
}
