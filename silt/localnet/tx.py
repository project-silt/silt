#!/usr/bin/env python3
"""Submit test transactions to the silt-p3 network (runs inside the silt-p3-py container,
which has `substrate-interface`: `docker cp tx.py silt-p3-py:/tx.py`).

  tx.py fund PREFIX N SILT         Alice sends SILT to //PREFIX1 … //PREFIXN (one batch)
  tx.py bond NAME PUBHEX POPHEX    //NAME bonds a seat with key PUBHEX and proof POPHEX
  tx.py bond-file FILE             one "NAME PUBHEX POPHEX" per line, all submitted at once
  tx.py redraw MSGHEX SIGHEX       unsigned emergency re-draw (output of `emergency sign-redraw`)
  tx.py address NAME               SS58 address of //NAME
  tx.py genesis                    genesis hash
  tx.py events N                   Seats events of the last N blocks
  tx.py emergency                  emergency nonce, last noted finality, current slot
  tx.py issuance                   total SILT issuance (rao) at the finalized block

Test keys and dev accounts only.
"""
import sys

from substrateinterface import Keypair, SubstrateInterface

URL = "ws://silt-p3-n1:9944"
RAO = 10**9


def sig_parts(h):
    b = h[2:] if h.startswith("0x") else h
    assert len(b) == 3309 * 2, "signature must be 3,309 bytes"
    return ("0x" + b[: 2048 * 2], "0x" + b[2048 * 2:])


def main():
    s = SubstrateInterface(url=URL)
    cmd = sys.argv[1]
    if cmd == "genesis":
        print(s.get_block_hash(0))
    elif cmd == "address":
        print(Keypair.create_from_uri("//" + sys.argv[2]).ss58_address)
    elif cmd == "fund":
        prefix, n, amount = sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
        alice = Keypair.create_from_uri("//Alice")
        calls = [
            s.compose_call("Balances", "transfer_keep_alive", {
                "dest": Keypair.create_from_uri(f"//{prefix}{i}").ss58_address,
                "value": amount * RAO,
            })
            for i in range(1, n + 1)
        ]
        batch = s.compose_call("Utility", "batch_all", {"calls": calls})
        r = s.submit_extrinsic(s.create_signed_extrinsic(batch, keypair=alice), wait_for_inclusion=True)
        print("funded", n, "block", r.block_hash, "ok" if r.is_success else r.error_message)
    elif cmd in ("bond", "bond-file"):
        if cmd == "bond":
            rows = [sys.argv[2:5]]
        else:
            rows = [l.split() for l in open(sys.argv[2]) if l.strip()]
        sent = []
        for name, pub, pop in rows:
            kp = Keypair.create_from_uri("//" + name)
            call = s.compose_call("Seats", "bond_seat", {
                "key": {"scheme": 0, "public": pub},
                "pop": sig_parts(pop),
            })
            ext = s.create_signed_extrinsic(call, keypair=kp)
            sent.append((name, s.submit_extrinsic(ext, wait_for_inclusion=False)))
        for name, r in sent:
            print("bond", name, r.extrinsic_hash)
    elif cmd == "redraw":
        msg, sig = sys.argv[2], sys.argv[3]
        m = bytes.fromhex(msg[2:] if msg.startswith("0x") else msg)
        nonce = int.from_bytes(m[0:4], "little")
        number = int.from_bytes(m[4:8], "little")
        h = "0x" + m[8:40].hex()
        call = s.compose_call("Seats", "emergency_redraw", {
            "msg": {"nonce": nonce, "finalized_number": number, "finalized_hash": h},
            "signature": sig_parts(sig),
        })
        ext = s.create_unsigned_extrinsic(call)
        try:
            r = s.submit_extrinsic(ext, wait_for_inclusion=True)
            print("redraw", "ok" if r.is_success else r.error_message, r.block_hash)
        except Exception as e:  # rejected by the pool (validate_unsigned)
            print("redraw rejected:", e)
    elif cmd == "emergency":
        nonce = s.query("Seats", "EmergencyNonce").value
        noted = s.query("Seats", "LastNoted").value
        slot = s.query("Seats", "CurrentSlot").value
        print(nonce, noted[0], noted[1], noted[2], slot)
    elif cmd == "issuance":
        fh = s.rpc_request("chain_getFinalizedHead", [])["result"]
        num = s.get_block_header(fh)["header"]["number"]
        print(num, s.query("Balances", "TotalIssuance", block_hash=fh).value)
    elif cmd == "events":
        n = int(sys.argv[2])
        head = s.get_block_header()["header"]["number"]
        for b in range(max(1, head - n + 1), head + 1):
            bh = s.get_block_hash(b)
            for e in s.get_events(bh):
                v = e.value
                if v["module_id"] == "Seats":
                    print(b, v["event_id"], v.get("attributes"))
    else:
        print(__doc__)


if __name__ == "__main__":
    main()
