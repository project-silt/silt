"""Check signer rewards and recovery on the persistent four-seat practice chain.

Run before adding nominations. The four candidates must have their original
equal self-bonds and all five nodes must agree before this pauses validator v4.
"""
import argparse
import json
from pathlib import Path
import subprocess

from sdk_docker import CLIENTS, REWARD, ROOT, docker, parallel, require, wait
from sdk_signer_rewards import audit_block


class Peer:
    def __init__(self, node, genesis):
        self.name = node["container"]
        self.genesis = genesis
        self.rpc_endpoint = "http://127.0.0.1:" + str(node.get("rpc_port", 9944))

    def inside(self, *args, stdin=None, timeout=60):
        return docker("exec", "-i", self.name, *args, input_text=stdin, timeout=timeout)

    def checkpoint(self, height=None):
        code = """
import json,sys
from sdk_wallet import rpc
url, genesis, height = sys.argv[1:]
assert rpc(url, "chain_getBlockHash", [0]) == genesis, "wrong genesis"
tip = rpc(url, "chain_getFinalizedHead", [])
number = int(rpc(url, "chain_getHeader", [tip])["number"], 16)
best = int(rpc(url, "chain_getHeader", [])["number"], 16)
block = rpc(url, "chain_getBlockHash", [int(height)]) if height and number >= int(height) else None
print(json.dumps([number, best, block]))
"""
        return json.loads(self.inside("env", "PYTHONPATH=" + CLIENTS, "python3", "-c",
                                      code, self.rpc_endpoint, self.genesis, "" if height is None else str(height)))


def run():
    config = json.loads((ROOT / ".runs/private-testnet/network.json").read_text())
    keys = ("v1", "v2", "v3", "v4")
    nodes = config["nodes"]
    peers = {role: Peer(nodes[role], config["genesis"]) for role in (*keys, "observer")}
    accounts = {role: nodes[role]["account"] for role in keys}
    require(len(set(accounts.values())) == 4, "four distinct validators required")
    observer = peers["observer"]
    online = [peers[role] for role in ("v1", "v2", "v3", "observer")]

    def row(height):
        wait("archive finality", lambda: observer.checkpoint()[0] >= height, 180)
        return audit_block(observer, height, accounts, set(accounts.values()), {}, 20, nominees_active=False)

    def agree(selected, height, block):
        wait("finalized hash agreement", lambda: all(p[2] == block for p in
             parallel(selected, lambda peer: peer.checkpoint(height))), 180)

    first = max(35, observer.checkpoint()[0])
    for height in range(first, first + 20):
        baseline = row(height)
        if set(baseline["signers"]) == set(keys):
            break
    else:
        raise RuntimeError("did not observe all four validators signing")
    agree(list(peers.values()), height, baseline["block"])
    command = str(ROOT / "silt-testnet")
    try:
        subprocess.run([command, "stop", "v4"], check=True, timeout=120)
        state = docker("inspect", "--format", "{{.State.Running}}", peers["v4"].name)
        require(state == "false", "v4 container is still running")
        last_possible_vote = max(p[1] for p in parallel(online, lambda peer: peer.checkpoint()))
        # A child pays the previous block's signers. Exclude any vote in flight.
        rows = [row(h) for h in range(last_possible_vote + 3, last_possible_vote + 8)]
        for payout in rows:
            credits = {name: wallet["credit"] for name, wallet in payout["wallets"].items()}
            require(set(payout["signers"]) == set(keys[:3]) and credits["v4"] == 0,
                    "inactive validator received a reward or a live signer was absent")
            require(sum(credits.values()) == REWARD and payout["unpaidBurned"] == 0,
                    "the active signers did not receive the full subsidy")
            require(payout["wallets"]["v4"]["bonded"] == baseline["wallets"]["v4"]["bonded"],
                    "inactive validator principal changed")
        agree(online, rows[-1]["height"], rows[-1]["block"])
    finally:
        subprocess.run([command, "start", "v4"], check=True, timeout=180)
    start = max(rows[-1]["height"] + 1, observer.checkpoint()[0])
    for height in range(start, start + 40):
        recovered = row(height)
        if "v4" in recovered["signers"] and recovered["wallets"]["v4"]["credit"] > 0:
            break
    else:
        raise RuntimeError("v4 did not resume signing")
    agree(list(peers.values()), height, recovered["block"])
    return dict(genesis=config["genesis"], image=config["image"], baseline=baseline, outage=rows,
                resumed=recovered, allFiveFinalized=dict(height=height, hash=recovered["block"]))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    require(not args.output.exists(), "choose a new receipt path")
    result = run()
    with args.output.open("x") as stream:
        json.dump(result, stream, indent=2)
        stream.write("\n")
    print("All five finalized the recovered chain:", result["allFiveFinalized"])
