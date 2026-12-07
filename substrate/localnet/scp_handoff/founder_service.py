"""Unattended private v45 singleton validator, using loopback SDK RPC and a durable candidate journal."""
import argparse
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import time
from urllib.error import URLError

ROSTER = "0x" + "60e157355048e5285c9250d1afa73ff1" * 2
from bonded_native_peer import compact_vote, rpc
from bonded_wire import batch, blob, unpack, vector


def run(args):
    password = None
    if getattr(args, "password_fd", None) is not None:
        with os.fdopen(args.password_fd, "r") as pipe:
            password = pipe.readline(4098).removesuffix("\n")
        if not password or len(password) > 4096:
            raise ValueError("invalid validator unlock input")
    config = json.loads(args.anchor.read_bytes())
    if password is not None:
        from validator_service import run as run_bonded
        return run_bonded(args, password, config)
    pk = config["publicKeys"]["founder"]
    if config["threshold"] != 1 or set(config["publicKeys"]) != {"founder"} or "successor" in config:
        raise ValueError("the founder service requires a singleton bonded bootstrap")
    identity = hashlib.sha384(b"silt-ml-dsa-65-account-v9\0" + unpack(pk)).digest()[:32].hex()
    args.state.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (args.state/"service.lock").open("a+b") as lock, contextlib.closing(sqlite3.connect(args.state/"journal.sqlite")) as db:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        db.execute("PRAGMA synchronous=FULL")
        db.execute("CREATE TABLE IF NOT EXISTS network(genesis TEXT PRIMARY KEY, terminal TEXT, founder TEXT)")
        db.execute("CREATE TABLE IF NOT EXISTS decisions(height INTEGER PRIMARY KEY, parent TEXT, body TEXT, completed INTEGER DEFAULT 0)")
        network = (config["genesis"], config["terminal"], pk)
        with db:
            if not db.execute("SELECT COUNT(*) FROM network").fetchone()[0]:
                db.execute("INSERT INTO network VALUES(?,?,?)", network)
        if db.execute("SELECT * FROM network").fetchone() != network:
            raise ValueError("journal belongs to a different founding chain or key")
        while True:
            try:
                if rpc("chain_getBlockHash",0) != "0x"+config["genesis"]:
                    raise ValueError("wrong SDK genesis")
                parent = rpc("chain_getFinalizedHead")
                num = int(rpc("chain_getHeader",parent)["number"],16)
                if num <= 400000:
                    parent = rpc("chain_getBlockHash",400000)
                    if parent is None:
                        time.sleep(1)
                        continue
                    if parent != "0x"+config["terminal"]:
                        raise ValueError("unexpected terminal PoW parent")
                    num = 400000
                else:
                    if rpc("chain_getBlockHash",400000) != "0x"+config["terminal"]:
                        raise ValueError("unexpected terminal ancestry")
                version = rpc("state_getRuntimeVersion",parent)
                from mainnet_activation import MAINNET_SCP_SPEC
                expected = ("silt-pq", MAINNET_SCP_SPEC) if getattr(args, "production", False) else ("silt-scp-lab", 45)
                if (version["specName"], version["specVersion"]) != expected:
                    raise ValueError("this service is staged for a different SCP runtime")
                h = num + 1
                first = h == 400001
                roster = {"founder" if first else identity: pk}
                if not first and rpc("state_getStorage",ROSTER,parent) != "0x" + (b"\x00\x04" + blob(unpack(pk))).hex():
                    raise ValueError("the finalized roster now needs another signer or voting key")
                anchor = dict(genesis=config["genesis"],terminal=parent[2:],threshold=1,publicKeys=roster)
                def engine(value, attendance=False):
                    result = subprocess.run([args.engine,"-private-bonded-founder",args.key],capture_output=True,
                        input=json.dumps(dict(Anchor=anchor,Height=h,Value=value,Attendance=attendance,
                            **(dict(Wallet=str(args.wallet),Password=password,Journal=str(args.state/"encrypted-signing")) if password is not None else {}))),text=True,check=True,timeout=25)
                    return json.loads(result.stdout)
                last = db.execute("SELECT height,parent,body,completed FROM decisions ORDER BY height DESC LIMIT 1").fetchone()
                if last and last[0] >= h and (last[0] != h or last[1] != parent):
                    raise ValueError("local SDK is behind or differs from the signing journal")
                if last and last[0] < h:
                    recorded_hash = json.loads(last[2])["hash"]
                    if rpc("chain_getBlockHash",last[0]) != recorded_hash:
                        raise ValueError("finalized history differs from signing journal")
                if last and last[0] == h:
                    cand = json.loads(last[2])
                else:
                    prior = vector([])
                    if not first:
                        cert, = [proof for kind,proof in rpc("chain_getBlock",parent)["justifications"]
                                if (bytes.fromhex(kind[2:]) if isinstance(kind,str) else bytes(kind)) == b"SSCP"]
                        wire = bytes.fromhex(cert[2:]) if isinstance(cert,str) else bytes(cert)
                        if num == 400001:
                            prior = vector([compact_vote(json.loads(wire)["envelopes"][0],["founder"])])
                        else:
                            prior = wire
                    checks = [engine(parent[2:],True)] if first else []
                    cand = rpc("silt_privateScpCandidate",parent,batch(unpack(pk) if first else None,prior,vector([]),checks))
                    with db:
                        db.execute("INSERT INTO decisions(height,parent,body) VALUES(?,?,?)",(h,parent,json.dumps(cand)))
                try:
                    chosen = rpc("silt_privateScpValidateForVote",cand["block"])
                except RuntimeError as exc:
                    if "expired SCP slot" not in str(exc): raise
                    # The SDK explicitly refuses expired proposals unless it has already
                    # persisted this exact selection. Only an unsigned attempt can expire.
                    if last and last[0] == h and last[3]: raise
                    with db:
                        db.execute("DELETE FROM decisions WHERE height=? AND completed=0",(h,))
                    continue
                if chosen != cand["hash"] or cand["height"] != h:
                    raise ValueError("SDK selected a different candidate")
                with db:
                    db.execute("UPDATE decisions SET completed=1 WHERE height=?", (h,))
                cert = engine(chosen[2:])
                wire = json.dumps(cert).encode() if first else vector([compact_vote(cert["envelopes"][0],[identity])])
                if rpc("silt_privateScpImport",cand["block"],"0x"+wire.hex()) != chosen:
                    raise ValueError("wrong imported hash")
                print(json.dumps(dict(height=h,hash=chosen)),flush=True)
            except (URLError, ConnectionError, TimeoutError, OSError) as exc:
                if not isinstance(exc,(URLError, ConnectionError, TimeoutError)): raise
                time.sleep(.4)
            except RuntimeError as exc:
                if "waiting for next SCP slot" not in str(exc): raise
                time.sleep(.15)


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("anchor","key","engine","state"):
        p.add_argument("--"+name,required=True,type=Path)
    p.add_argument("--wallet",type=Path)
    p.add_argument("--password-fd",type=int)
    p.add_argument("--production",action="store_true")
    args = p.parse_args()
    if args.password_fd is not None and args.wallet is None:
        p.error("--password-fd requires --wallet")
    run(args)
