#!/usr/bin/env python3
"""Run an archived Silt full node and follow the signed SCP activation schedule."""
import argparse
import json
import os
from pathlib import Path
import sys


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base-path", required=True, type=Path, help="node database directory")
    p.add_argument("--state", required=True, type=Path, help="persistent operator and signing journals")
    p.add_argument("--key", type=Path, help="encrypted voting key (omit for an observer)")
    p.add_argument("--join", action="store_true", help="use a bonded account other than the founder")
    p.add_argument("--mine-to", help="keep mining to the existing payout address through block 400,000")
    p.add_argument("--password-fd", type=int, help="private inherited descriptor for unattended unlock")
    args = p.parse_args()
    if args.key is None and (args.join or args.password_fd is not None):
        p.error("--join and --password-fd require --key")
    root = Path(__file__).resolve().parent
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(root/"launcher"))
    from validator_launcher import supervise
    plan = json.loads((root/"activation.json").read_text())
    args.state = args.state.expanduser().resolve()
    args.state.mkdir(mode=0o700, parents=True, exist_ok=True)
    if args.key is not None:
        args.key = args.key.expanduser().resolve(strict=True)
    args.base_path = args.base_path.expanduser().resolve()
    args.state = args.state.resolve()
    args.production = True
    args.observer = args.key is None
    args.roster = root/"founder-public.json"
    args.wallet = root/"bin/silt-wallet"
    args.engine = root/"bin/silt-validator"
    args.genesis = plan["genesis"]
    args.checkpoint = (plan["checkpointHeight"], plan["checkpointHash"])
    node = [str(root/"bin/silt-sdk-node"), "--chain", str(root/"silt-mainnet.raw.json"),
            "--base-path", str(args.base_path), "--state-pruning", "archive", "--blocks-pruning", "archive",
            "--listen-addr", "/ip4/0.0.0.0/tcp/30333", "--no-mdns", "--no-prometheus",
            "--no-telemetry", "--rpc-methods", "unsafe", "--db-cache", "24",
            "--trie-cache-size", "4194304", "--max-runtime-instances", "2", "--runtime-cache-size", "1"]
    if args.mine_to:
        node.extend(["--mine-to", args.mine_to, "--mine-until", str(plan["lastPowHeight"])])
    args.node_command = node
    import signal
    def stop(_number, _frame):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, stop)
    os.umask(0o077)
    supervise(args)


if __name__ == "__main__":
    main()
