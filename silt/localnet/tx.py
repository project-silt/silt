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
  tx.py transfer K                  Alice sends 1 SILT to //LoadK (light load)
  tx.py conservation FROM TO       every EpochRewarded in blocks FROM..TO paid out exactly its pot
  tx.py issuance                   total SILT issuance (rao) at the finalized block

Test keys and dev accounts only: fixed ML-DSA-65 dev keys signed through silt_pq (pq.py; copy
it and the silt_pq binary into the container too, SILT_PQ=path). Silt refuses classical signers.
"""
import os
import sys

from substrateinterface import SubstrateInterface

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pq import PqSigner  # noqa: E402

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
        print(PqSigner("//" + sys.argv[2]).ss58_address)
    elif cmd == "fund":
        prefix, n, amount = sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
        alice = PqSigner("//Alice")
        calls = [
            s.compose_call("Balances", "transfer_keep_alive", {
                "dest": PqSigner(f"//{prefix}{i}").ss58_address,
                "value": amount * RAO,
            })
            for i in range(1, n + 1)
        ]
        batch = s.compose_call("Utility", "batch_all", {"calls": calls})
        r = alice.submit_call(s.url, batch.data.to_hex())
        print("funded", n, "block", r["block_hash"], "ok" if r["success"] else r["message"])
    elif cmd in ("bond", "bond-file"):
        if cmd == "bond":
            rows = [sys.argv[2:5]]
        else:
            rows = [l.split() for l in open(sys.argv[2]) if l.strip()]
        sent = []
        for name, pub, pop in rows:
            kp = PqSigner("//" + name)
            call = s.compose_call("Seats", "bond_seat", {
                "key": {"scheme": 0, "public": pub},
                "pop": sig_parts(pop),
            })
            sent.append((name, kp.submit_call(s.url, call.data.to_hex())))
        for name, r in sent:
            print("bond", name, r["extrinsic_hash"], "ok" if r["success"] else r["message"])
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
    elif cmd == "transfer":
        alice = PqSigner("//Alice")
        dest = PqSigner("//Load" + sys.argv[2]).ss58_address
        call = s.compose_call("Balances", "transfer_keep_alive", {"dest": dest, "value": RAO})
        r = alice.submit_call(s.url, call.data.to_hex())
        print("transfer", r["extrinsic_hash"])
    elif cmd == "conservation":
        lo, hi = int(sys.argv[2]), int(sys.argv[3])
        ok = bad = 0
        for b in range(lo, hi + 1):
            bh = s.get_block_hash(b)
            for e in s.get_events(bh):
                v = e.value
                if v["module_id"] == "Seats" and v["event_id"] == "EpochRewarded":
                    a = v["attributes"]
                    prev = s.get_block_hash(b - 1)
                    pot = s.query("Seats", "EpochPot", [a["epoch"]], block_hash=prev).value
                    # The payout block's own subsidy is credited to the ending epoch first.
                    minted = (s.query("Balances", "TotalIssuance", block_hash=bh).value
                              - s.query("Balances", "TotalIssuance", block_hash=prev).value)
                    if a["per_seat"] * a["seats"] + a["dust"] == pot + minted:
                        ok += 1
                    else:
                        bad += 1
                        print("MISMATCH", b, a, pot)
        print({"epochs_checked": ok + bad, "exact": ok, "mismatched": bad})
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
