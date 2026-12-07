"""Verify that a new node can join from genesis after an older network begins staking."""
import argparse
import json
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from sdk_docker import CLIENTS, docker, wait
from sdk_funded_localnet import launch_funded_localnet
from sdk_wallet import require

REWARD = 250_000_000


def read_history(node, height):
    # Execute each read on that node's own RPC, including the independent late joiner.
    code = """
import json, sys
sys.path.insert(0, sys.argv[1])
from sdk_wallet import Chain
endpoint, genesis, limit = json.load(sys.stdin)
chain = Chain("silt-wallet", endpoint, genesis)
assert chain.head()[0] >= limit
blocks = []
parent = None
for height in range(limit + 1):
    block = chain.call("chain_getBlockHash", height)
    header = chain.call("chain_getHeader", block)
    assert int(header["number"], 16) == height and (height == 0 or header["parentHash"] == parent)
    if height == 0:
        assert block == genesis
    supply = chain.query("Supply", block)
    blocks.append([block, header["stateRoot"], header["digest"]["logs"], supply["pow"], supply["pos"]])
    parent = block
print(json.dumps(blocks))
"""
    request = json.dumps([node.endpoint, node.genesis, height])
    return json.loads(node.inside("python3", "-c", code, CLIENTS, stdin=request, timeout=240))


def run(home, previous_image, candidate_image, wallet):
    previous = docker("image", "inspect", "--format", "{{.Id}}", previous_image)
    candidate = docker("image", "inspect", "--format", "{{.Id}}", candidate_image)
    require(previous != candidate, "the late joiner must run the new node binary")
    with launch_funded_localnet(home, previous, wallet, expected_version=32) as (chain, _, meta):
        terminal = meta["launch"]["finalMiningHeight"]
        wait("older network produced unslotted staking history", lambda: chain.head()[0] >= terminal + 5)
        before_join = chain.head()[0]
        joiner = meta["startArchiveObserver"](candidate)
        tip = before_join + 3
        wait("new binary imported old and newly finalized blocks", lambda: joiner.final() >= tip, 180)
        wait("original observer agrees the comparison height finalized", lambda: chain.head()[0] >= tip)
        original = read_history(meta["observer"], tip)
        replay = read_history(joiner, tip)
        require(replay == original, "late observer disagrees on block, state root, digest or issuance")
        for height, (_, _, logs, pow_grains, pos_grains) in enumerate(replay):
            require(pow_grains == min(height, terminal) * REWARD
                    and pos_grains == max(0, height - terminal) * REWARD, "incorrect historical issuance")
            if height > terminal:
                require(not logs, "expected legacy staking headers without a slot digest")
        return dict(originalImage=previous, joiningImage=candidate, genesis=chain.genesis,
                    originalRuntime=chain.call("state_getRuntimeVersion", replay[-1][0])["specVersion"],
                    terminalMiningHeight=terminal, finalizedBeforeJoin=before_join, checkedThrough=tip,
                    matchedHeights=len(replay), matchedFinalizedHash=replay[-1][0],
                    matchedStateRoot=replay[-1][1], finalPowGrains=replay[-1][3], finalPosGrains=replay[-1][4])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--old-image", default="silt-sdk:quantum-accounts-v32")
    parser.add_argument("--image", default="silt-sdk:aligned-slots-v33")
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="silt-replay-") as home:
        report = run(Path(home) / "network", args.old_image, args.image, args.wallet.resolve())
    with args.output.open("x") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    print(f"Replayed {report['matchedHeights']} finalized heights on the joining node.", flush=True)
