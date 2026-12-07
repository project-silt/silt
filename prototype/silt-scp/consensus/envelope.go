package main

import (
	"crypto/mldsa"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/bobg/scp"
)

// Only this harness's five upstream message types and digest values are issued.
// JSON struct fields have a fixed order. The phase tag distinguishes union arms.
// C is an upstream debug counter which never influences SCP decisions.
type envelope struct {
	*scp.Msg
	signature []byte
}

func statementBytes(session string, m *scp.Msg) ([]byte, error) {
	return json.Marshal(signedStatement{"silt-scp-private-rehearsal", session, m.I, m.V, m.Q, phase(m.T), m.T})
}

func seal(session string, sender scp.NodeID, key *mldsa.PrivateKey, m *scp.Msg) (*envelope, error) {
	if sender != m.V {
		return nil, errors.New("SCP node emitted another sender's statement")
	}
	body, err := statementBytes(session, m)
	if err != nil {
		return nil, err
	}
	signature, err := key.Sign(rand.Reader, body, &mldsa.Options{Context: signatureDomain})
	if err != nil {
		return nil, err
	}
	return &envelope{m, signature}, nil
}

func verify(session string, public map[scp.NodeID]*mldsa.PublicKey, env *envelope) error {
	key := public[env.V]
	if key == nil {
		return fmt.Errorf("unknown SCP signer %s", env.V)
	}
	body, err := statementBytes(session, env.Msg)
	if err != nil {
		return err
	}
	return mldsa.Verify(key, body, env.signature, &mldsa.Options{Context: signatureDomain})
}

// Each protocol instance owns an output channel and its own ephemeral key.
// Its emitted statements, including EXTERNALIZE, are authenticated before routing.
func signOutgoing(session string, sender scp.NodeID, key *mldsa.PrivateKey, local <-chan *scp.Msg, network chan<- *envelope) {
	for m := range local {
		env, err := seal(session, sender, key, m)
		if err != nil {
			panic(err)
		}
		network <- env
	}
}
