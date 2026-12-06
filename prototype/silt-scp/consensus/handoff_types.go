package main

import (
	"encoding/hex"
	"github.com/bobg/scp"
	"strings"
)

type digest string

func (v digest) Less(w scp.Value) bool { return v < w.(digest) }
func (v digest) Combine(w scp.Value, _ scp.SlotID) scp.Value {
	if v.Less(w) {
		return v
	}
	return w
}
func (v digest) IsNil() bool    { return v == "" }
func (v digest) Bytes() []byte  { b, _ := hex.DecodeString(string(v)); return b }
func (v digest) String() string { return string(v) }

func phase(t scp.Topic) string {
	switch t.(type) {
	case *scp.NomTopic:
		return "nominate"
	case *scp.NomPrepTopic:
		return "nominate_prepare"
	case *scp.PrepTopic:
		return "prepare"
	case *scp.CommitTopic:
		return "confirm"
	case *scp.ExtTopic:
		return "externalize"
	default:
		panic("unknown SCP topic")
	}
}

type signedStatement struct {
	Network string     `json:"network"`
	Session string     `json:"session"`
	Slot    scp.SlotID `json:"slot"`
	Sender  scp.NodeID `json:"sender"`
	Quorum  scp.QSet   `json:"quorum"`
	Phase   string     `json:"phase"`
	Topic   scp.Topic  `json:"topic"`
}

const signatureDomain = "silt-scp-prototype/consensus-envelope/v1"

func validDigest(v string) bool {
	b, err := hex.DecodeString(v)
	return err == nil && len(b) == 32 && v == strings.ToLower(v)
}
