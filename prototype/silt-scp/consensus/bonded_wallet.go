package main

import (
	"crypto/sha512"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"

	"github.com/bobg/scp"
)

// The caller authenticates rosterBytes against the parent header's state root.
func verifyBondedWallet(genesis, parent string, height int, value string, rosterBytes, certificate []byte) error {
	if height <= terminalHeight+1 || !validDigest(value) || len(rosterBytes) < 2 || rosterBytes[0] != 0 {
		return errors.New("invalid bonded target or roster")
	}
	rosterBytes = rosterBytes[1:]
	count, err := compactU32(&rosterBytes)
	if err != nil || count == 0 || count > 128 {
		return errors.New("invalid bonded roster size")
	}
	keys := make(map[scp.NodeID][]byte)
	ids := make([]scp.NodeID, 0, count)
	for i := uint32(0); i < count; i++ {
		size, err := compactU32(&rosterBytes)
		if err != nil || size != 1952 || len(rosterBytes) < 1952 {
			return errors.New("invalid bonded public key")
		}
		key := rosterBytes[:1952]
		rosterBytes = rosterBytes[1952:]
		digest := sha512.New384()
		digest.Write([]byte("silt-ml-dsa-65-account-v9\x00"))
		digest.Write(key)
		id := scp.NodeID(hex.EncodeToString(digest.Sum(nil)[:32]))
		if len(ids) > 0 && ids[len(ids)-1] >= id {
			return errors.New("noncanonical bonded roster")
		}
		keys[id] = key
		ids = append(ids, id)
	}
	if len(rosterBytes) != 0 {
		return errors.New("trailing bonded roster bytes")
	}
	threshold := 2*int(count)/3 + 1
	trust, err := makeBoundedTrust(handoffAnchor{Genesis: genesis, Terminal: parent, Threshold: threshold, PublicKeys: keys}, 128)
	if err != nil {
		return err
	}
	n, err := compactU32(&certificate)
	if err != nil || int(n) < threshold || n > count {
		return errors.New("insufficient or excess bonded ballots")
	}
	previous := -1
	for i := uint32(0); i < n; i++ {
		if len(certificate) < 9 {
			return errors.New("short bonded ballot")
		}
		index := int(certificate[0])
		counter := binary.LittleEndian.Uint32(certificate[1:5])
		high := binary.LittleEndian.Uint32(certificate[5:9])
		certificate = certificate[9:]
		size, err := compactU32(&certificate)
		if err != nil || size != 3309 || len(certificate) < 3309 || index <= previous || index >= len(ids) ||
			counter == 0 || high < counter || high > 2147483647 {
			return errors.New("invalid bonded ballot")
		}
		previous = index
		id := ids[index]
		topic := &scp.ExtTopic{C: scp.Ballot{N: int(counter), X: digest(value)}, HN: int(high)}
		msg := scp.NewMsg(id, scp.SlotID(height), trust.quorum(id), topic)
		statement, err := json.Marshal(signedStatement{handoffNetwork, trust.session, msg.I, id, msg.Q, phase(msg.T), msg.T})
		if err != nil {
			return err
		}
		if _, err = trust.open(wireEnvelope{statement, certificate[:3309]}, height, value); err != nil {
			return err
		}
		certificate = certificate[3309:]
	}
	if len(certificate) != 0 {
		return errors.New("trailing bonded certificate bytes")
	}
	return nil
}
