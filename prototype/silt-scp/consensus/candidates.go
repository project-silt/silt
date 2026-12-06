package main

import (
	"fmt"
	"slices"

	"github.com/bobg/scp"
)

// The application supplies the candidate digests each replica accepted after
// checking receipts and computing its local mandatory-inclusion constraints.
type candidatePolicy struct {
	initial map[scp.NodeID]string
	allowed map[scp.NodeID]map[string]bool
}

func (n *network) policy(r request) (*candidatePolicy, error) {
	if !validDigest(r.Value) {
		return nil, fmt.Errorf("expected lower-case 32-byte value hash")
	}
	p := &candidatePolicy{map[scp.NodeID]string{}, map[scp.NodeID]map[string]bool{}}
	for _, id := range identities {
		p.initial[id] = r.Value
		p.allowed[id] = map[string]bool{r.Value: true}
	}
	for id, values := range r.Admissible {
		if n.nodes[id] == nil || len(values) == 0 {
			return nil, fmt.Errorf("invalid admissible list for %q", id)
		}
		allowed := make(map[string]bool)
		for _, v := range values {
			if !validDigest(v) || allowed[v] {
				return nil, fmt.Errorf("invalid or duplicate admissible value for %s", id)
			}
			allowed[v] = true
		}
		p.allowed[id] = allowed
	}
	for id, v := range r.Nominations {
		if n.nodes[id] == nil || !validDigest(v) {
			return nil, fmt.Errorf("invalid nomination for %q", id)
		}
		p.initial[id] = v
	}
	for _, id := range identities {
		if !p.allowed[id][p.initial[id]] {
			return nil, fmt.Errorf("%s cannot nominate a locally inadmissible value", id)
		}
	}
	return p, nil
}

func nominations(t scp.Topic) scp.ValueSet {
	switch v := t.(type) {
	case *scp.NomTopic:
		return v.X.Union(v.Y)
	case *scp.NomPrepTopic:
		return v.X.Union(v.Y)
	default:
		return nil
	}
}

// An authenticated envelope mentioning a locally invalid value is discarded
// whole. Do not rewrite a peer's signed statement, or accept ballot fields
// merely because the accompanying nomination fields passed.
func (p *candidatePolicy) accepts(id scp.NodeID, t scp.Topic) bool {
	valid := func(v scp.Value) bool {
		return v == nil || v.IsNil() || p.allowed[id][v.String()]
	}
	for _, v := range nominations(t) {
		if !valid(v) {
			return false
		}
	}
	switch v := t.(type) {
	case *scp.NomPrepTopic:
		return valid(v.B.X) && valid(v.P.X) && valid(v.PP.X)
	case *scp.PrepTopic:
		return valid(v.B.X) && valid(v.P.X) && valid(v.PP.X)
	case *scp.CommitTopic:
		return valid(v.B.X)
	case *scp.ExtTopic:
		return valid(v.C.X)
	case *scp.NomTopic:
		return true
	default:
		return false
	}
}

func (r *receipt) noteNominations(m *envelope) {
	for _, value := range nominations(m.T) {
		v := value.String()
		if !slices.Contains(r.SignedNominations[m.V], v) {
			r.SignedNominations[m.V] = append(r.SignedNominations[m.V], v)
		}
	}
}
