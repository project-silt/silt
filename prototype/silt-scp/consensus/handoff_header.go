package main

import (
	"encoding/binary"
	"encoding/hex"
	"errors"

	"golang.org/x/crypto/blake2b"
)

// Take a canonical SCALE Compact<u32> from a bounded header or digest item.
func compactU32(data *[]byte) (uint32, error) {
	b := *data
	if len(b) == 0 {
		return 0, errors.New("missing SCALE compact")
	}
	var n uint32
	var width int
	switch b[0] & 3 {
	case 0:
		width = 1
		n = uint32(b[0] >> 2)
	case 1:
		width = 2
		if len(b) < 2 {
			return 0, errors.New("short SCALE compact")
		}
		n = uint32(binary.LittleEndian.Uint16(b) >> 2)
		if n < 64 {
			return 0, errors.New("noncanonical SCALE compact")
		}
	case 2:
		width = 4
		if len(b) < 4 {
			return 0, errors.New("short SCALE compact")
		}
		n = binary.LittleEndian.Uint32(b) >> 2
		if n < 16384 {
			return 0, errors.New("noncanonical SCALE compact")
		}
	case 3:
		width = 5
		if b[0] != 3 || len(b) < 5 {
			return 0, errors.New("invalid SCALE u32")
		}
		n = binary.LittleEndian.Uint32(b[1:])
		if n < 1<<30 {
			return 0, errors.New("noncanonical SCALE compact")
		}
	}
	*data = b[width:]
	return n, nil
}

// A scheduled signer binds every locally approved and observed header to its
// own verified parent. The application supplies its independently executed candidate.
func checkHeader(encoded []byte, parent string, height int, value string) error {
	if len(encoded) < 32+1+64+1 || len(encoded) > 1<<20 || !validDigest(value) || hex.EncodeToString(encoded[:32]) != parent {
		return errors.New("invalid header size or parent")
	}
	hash := blake2b.Sum256(encoded)
	if hex.EncodeToString(hash[:]) != value {
		return errors.New("header differs from certified value")
	}
	tail := encoded[32:]
	number, err := compactU32(&tail)
	if err != nil || int(number) != height || len(tail) < 65 {
		return errors.New("wrong chain height or missing state roots")
	}
	tail = tail[64:]
	count, err := compactU32(&tail)
	if err != nil || uint64(count) > uint64(len(tail)) {
		return errors.New("invalid SCALE Digest")
	}
	for i := uint32(0); i < count; i++ {
		if len(tail) == 0 {
			return errors.New("missing digest item")
		}
		kind := tail[0]
		tail = tail[1:]
		switch kind {
		case 8:
			continue // RuntimeEnvironmentUpdated
		case 4, 5, 6:
			if len(tail) < 4 {
				return errors.New("missing consensus engine id")
			}
			tail = tail[4:]
		case 0: // Other
		default:
			return errors.New("unknown digest item")
		}
		n, err := compactU32(&tail)
		if err != nil || uint64(n) > uint64(len(tail)) {
			return errors.New("invalid digest payload length")
		}
		tail = tail[n:]
	}
	if len(tail) != 0 {
		return errors.New("trailing header data")
	}
	return nil
}
