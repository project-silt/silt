"""Read finalized release governance and prepare manifests for offline ML-DSA approval."""
import argparse
import json
import sys
from pathlib import Path

from sdk_wallet import Chain, local, require, supports_sdk


def snapshot(chain):
    height, block = chain.head()
    runtime = chain.call("state_getRuntimeVersion", block)
    require(runtime["specName"] == "silt-sdk" and supports_sdk(runtime["specVersion"], 26),
            "unsupported Silt release-steward runtime")
    keys = local(chain.wallet, "steward-storage")
    raw = {name: chain.call("state_getStorage", key, block) for name, key in keys.items()}
    policy = local(chain.wallet, "steward-decode-state", data=raw)
    require(policy is not None, "the finalized state has no release stewards")
    proposal = policy["proposal"]
    if proposal and "Rotate" in proposal["intent"]["change"]:
        incoming = proposal["intent"]["change"]["Rotate"]["members"]
        addresses = local(chain.wallet, "encode-addresses", data=incoming)
        current = {member["address"] for member in policy["members"]}
        proposed = []
        for index, address in enumerate(addresses):
            consent = "accepted" if policy["accepted_mask"] & (1 << index) else "awaiting acceptance"
            proposed.append(dict(address=address, status="retained" if address in current else consent))
        proposal["members"] = proposed
    return dict(genesis=chain.genesis, height=height, finalized=block,
                spec_version=runtime["specVersion"], **policy)


def draft(args, chain, state):
    intent = {key: state[key] for key in ("spec_version", "generation", "nonce")}
    if args.command == "draft-cancel":
        pending = state["proposal"]
        require(pending is not None and pending["proposal_hash"] == args.proposal_hash,
                "the named proposal differs from the proposal at the finalized head")
        change = {"Cancel": {"proposal_hash": args.proposal_hash}}
    else:
        require(state["proposal"] is None, "there is already an approved proposal")
        require(args.height > state["height"] + state["notice_blocks"],
                "choose a later activation height so the proposal can receive the entire notice period after inclusion")
        if args.command == "draft-rotation":
            # Sort the decoded identities in the runtime's canonical byte order.
            require(all(not member.startswith("bittensor:") for member in args.members),
                    "use the public account ID or prefix-42 address from each ML-DSA steward")
            accounts = sorted(local(chain.wallet, "decode-address", member)["account"] for member in args.members)
            require(accounts != sorted(member["account"] for member in state["members"]),
                    "choose at least one new steward for this rotation")
            change = {"Rotate": {"members": [list(bytes.fromhex(a)) for a in accounts],
                                 "earliest_height": args.height}}
        else:
            release = local(chain.wallet, "steward-hash-code", args.wasm)
            change = {"Upgrade": {"code_hash": release["code_hash"], "spec_version": args.target_version,
                                  "earliest_height": args.height}}
    request = dict(genesis=chain.genesis, intent=dict(**intent, change=change))
    local(chain.wallet, "steward-inspect", data=request)
    return request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--genesis", required=True, help="independently pinned network genesis hash")
    parser.add_argument("--wallet", default="silt-wallet", help="offline codec executable")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("status")
    rotate = commands.add_parser("draft-rotation")
    rotate.add_argument("--members", nargs=3, required=True)
    rotate.add_argument("--height", type=int, required=True)
    upgrade = commands.add_parser("draft-upgrade")
    upgrade.add_argument("--wasm", type=Path, required=True)
    upgrade.add_argument("--target-version", type=int, required=True)
    upgrade.add_argument("--height", type=int, required=True)
    cancel = commands.add_parser("draft-cancel")
    cancel.add_argument("--proposal-hash", required=True)
    args = parser.parse_args()
    chain = Chain(args.wallet, args.rpc, args.genesis)
    state = snapshot(chain)
    result = state if args.command == "status" else draft(args, chain, state)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError) as error:
        sys.exit(str(error))
