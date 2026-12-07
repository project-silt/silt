//go:build js && wasm

package main

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"syscall/js"
)

// The browser imports the operator's trust file independently of the RPC server.
// Verify the same canonical statements and ML-DSA domain as the native signer.
func main() {
	var trust *handoffTrust
	expose := func(name string, f func([]js.Value) error) {
		js.Global().Set(name, js.FuncOf(func(_ js.Value, args []js.Value) any {
			if err := f(args); err != nil {
				return err.Error()
			}
			return nil
		}))
	}
	expose("siltTrustSCP", func(args []js.Value) error {
		if len(args) != 2 {
			return errors.New("expected trust and genesis")
		}
		a, err := decodeAnchor([]byte(args[0].String()))
		if err != nil {
			return err
		}
		if a.Genesis != args[1].String() {
			return errors.New("SCP anchor belongs to another genesis")
		}
		trust, err = newTrust(a)
		return err
	})
	expose("siltCheckHeader", func(args []js.Value) error {
		if len(args) != 4 || len(args[0].String()) > 2<<20 {
			return errors.New("invalid SCP header")
		}
		raw, err := hex.DecodeString(args[0].String())
		if err != nil {
			return err
		}
		return checkHeader(raw, args[1].String(), args[2].Int(), args[3].String())
	})
	expose("siltVerifySCP", func(args []js.Value) error {
		if trust == nil || len(args) != 3 {
			return errors.New("missing SCP trust or certificate")
		}
		height, value, raw := args[0].Int(), args[1].String(), args[2].String()
		if height <= terminalHeight || !validDigest(value) || len(raw) > 1<<20 {
			return errors.New("invalid SCP target or certificate")
		}
		var cert handoffCertificate
		if err := json.Unmarshal([]byte(raw), &cert); err != nil {
			return err
		}
		return trust.at(height).check(cert, height, value)
	})
	expose("siltVerifyBonded", func(args []js.Value) error {
		if trust == nil || len(args) != 5 || len(args[3].String()) > 600000 || len(args[4].String()) > 1000000 {
			return errors.New("invalid bonded proof size")
		}
		roster, err := hex.DecodeString(args[3].String())
		if err != nil {
			return err
		}
		cert, err := hex.DecodeString(args[4].String())
		if err != nil {
			return err
		}
		return verifyBondedWallet(trust.Genesis, args[0].String(), args[1].Int(), args[2].String(), roster, cert)
	})
	js.Global().Call("siltSCPReady")
	select {}
}
