// Private chain experiment. Blocks carry signed bond and attendance operations.
// Finality comes from SCP ballots over the block hash using the parent's roster.
package main

import (
	"crypto/mldsa"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"math"

	"github.com/bobg/scp"
)

const experimentBond uint64 = 10_000_000_000
const experimentSubsidy uint64 = 250_000_000

type bondAccount struct {
	Free   uint64
	Bonded bool
	Seen   int
}
type bondOp struct {
	ID     scp.NodeID
	Kind   string
	Sig    []byte
	Public []byte `json:",omitempty"`
}
type bondBlock struct {
	Height int
	Parent string
	Ops    []bondOp
}
type privateBondChain struct {
	Height        int
	Head, Genesis string
	Accounts      map[scp.NodeID]bondAccount
	Keys          map[scp.NodeID][]byte
}

func blockDigest(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		panic(err)
	}
	h := sha256.Sum256(b)
	return hex.EncodeToString(h[:])
}
func (c privateBondChain) roster() (*handoffTrust, error) {
	members := map[scp.NodeID][]byte{}
	for id, a := range c.Accounts {
		if a.Bonded && a.Seen == c.Height {
			members[id] = c.Keys[id]
		}
	}
	return makeBoundedTrust(handoffAnchor{Genesis: c.Genesis, Terminal: c.Head, Threshold: 2*len(members)/3 + 1, PublicKeys: members}, 128)
}
func opBytes(c privateBondChain, id scp.NodeID, kind string) []byte {
	b, _ := json.Marshal([]any{c.Genesis, c.Height + 1, c.Head, id, kind})
	return b
}

const operationDomain = "silt/private-bond-chain/tx/v1"

func (c privateBondChain) execute(b bondBlock) (privateBondChain, error) {
	if b.Height != c.Height+1 || b.Parent != c.Head {
		return c, fmt.Errorf("stale parent")
	}
	next := c
	next.Accounts = maps.Clone(c.Accounts)
	next.Keys = maps.Clone(c.Keys)
	if len(b.Ops) > 128 {
		return c, fmt.Errorf("private experiment supports up to 128 active accounts")
	}
	var paid []scp.NodeID
	var previous scp.NodeID
	for _, op := range b.Ops {
		a, ok := next.Accounts[op.ID]
		if !ok || op.ID <= previous {
			return c, fmt.Errorf("unknown, duplicate or unsorted account")
		}
		previous = op.ID
		pk := c.Keys[op.ID]
		if op.Kind == "bond" {
			if accountID(op.Public) != op.ID {
				return c, fmt.Errorf("bond key does not own funded address")
			}
			pk = op.Public
		} else if len(op.Public) > 0 {
			return c, fmt.Errorf("unexpected key")
		}
		public, err := mldsa.NewPublicKey(mldsa.MLDSA65(), pk)
		if err != nil {
			return c, err
		}
		if err = mldsa.Verify(public, opBytes(c, op.ID, op.Kind), op.Sig, &mldsa.Options{Context: operationDomain}); err != nil {
			return c, err
		}
		switch op.Kind {
		case "bond":
			if a.Bonded || a.Free < experimentBond {
				return c, fmt.Errorf("invalid bond")
			}
			next.Keys[op.ID] = pk
			a.Bonded = true
			a.Free -= experimentBond
		case "attend":
			if !a.Bonded {
				return c, fmt.Errorf("missing bond")
			}
			paid = append(paid, op.ID)
		default:
			return c, fmt.Errorf("unknown operation")
		}
		a.Seen = b.Height
		next.Accounts[op.ID] = a
	}
	if len(paid) == 0 {
		return c, fmt.Errorf("missing attendance")
	}
	for i, id := range paid {
		a := next.Accounts[id]
		credit := experimentSubsidy / uint64(len(paid))
		if uint64(i) < experimentSubsidy%uint64(len(paid)) {
			credit++
		}
		if math.MaxUint64-a.Free < credit {
			return c, fmt.Errorf("reward overflow")
		}
		a.Free += credit
		next.Accounts[id] = a
	}
	next.Height = b.Height
	next.Head = blockDigest(b)
	return next, nil
}

type certifiedBondBlock struct {
	Block       bondBlock
	Certificate handoffCertificate
}

// Import always uses the previous finalized state for the signing set.
func (c privateBondChain) importBlock(record certifiedBondBlock) (privateBondChain, error) {
	r, err := c.roster()
	if err != nil {
		return c, err
	}
	if err = r.check(record.Certificate, c.Height+1, blockDigest(record.Block)); err != nil {
		return c, err
	}
	return c.execute(record.Block)
}

func replayBondChain(in io.Reader, pinned string) (privateBondChain, error) {
	var c privateBondChain
	d := json.NewDecoder(in)
	if err := d.Decode(&c); err != nil {
		return c, err
	}
	if !validDigest(pinned) || c.Height != 0 || c.Head != pinned || c.Genesis != pinned || blockDigest([]any{"bond-lab-v1", c.Accounts, c.Keys}) != pinned {
		return c, fmt.Errorf("genesis mismatch")
	}
	for {
		var record certifiedBondBlock
		err := d.Decode(&record)
		if err == io.EOF {
			return c, nil
		}
		if err != nil {
			return c, err
		}
		c, err = c.importBlock(record)
		if err != nil {
			return c, err
		}
	}
}

func accountID(pk []byte) scp.NodeID {
	h := sha256.Sum256(pk)
	return scp.NodeID(hex.EncodeToString(h[:]))
}
