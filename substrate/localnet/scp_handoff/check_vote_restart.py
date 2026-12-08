"""Verify the private SDK remembers exactly one timely candidate across a restart."""

import argparse
from contextlib import ExitStack
from pathlib import Path
import shutil
import time

from bonded_audit import proof_rows, sdk
from bonded_wire import batch, vector
from native_handoff import save


def check(source, work, binaries):
    work.mkdir(parents=True, mode=0o700, exist_ok=False)
    for name in ("anchor.json", "raw.json"):
        shutil.copyfile(source / name, work / name)
    database = Path("node/chains/silt-sdk-testnet/paritydb/full")
    shutil.copytree(source / database, work / database)
    with ExitStack() as first:
        rpc = sdk(first, work, binaries)
        parent = rpc("chain_getFinalizedHead")
        proof = rpc("chain_getBlock", parent)["justifications"][0][1]
        raw = bytes.fromhex(proof[2:]) if isinstance(proof, str) else bytes(proof)
        prior, end = proof_rows(raw)
        assert end == len(raw)
        inherent = batch(None, vector(prior), vector([]), [])
        sibling = rpc("silt_privateScpCandidate", parent, inherent)
        assert rpc("silt_privateScpValidateCandidate", sibling["block"]) == sibling["hash"]
        time.sleep(3.1)
        chosen = rpc("silt_privateScpCandidate", parent, inherent)
        assert chosen["hash"] != sibling["hash"]
        assert rpc("silt_privateScpValidateForVote", chosen["block"]) == chosen["hash"]
        conflict = rpc("silt_privateScpValidateForVote", sibling["block"], reject=True)
        assert "already saved" in conflict
    time.sleep(7)
    with ExitStack() as restarted:
        rpc = sdk(restarted, work, binaries)
        assert rpc("chain_getFinalizedHead") == parent
        assert rpc("silt_privateScpValidateForVote", chosen["block"]) == chosen["hash"]
        expired = rpc("silt_privateScpValidateCandidate", sibling["block"], reject=True)
        assert "expired" in expired
        assert "already saved" in rpc("silt_privateScpValidateForVote", sibling["block"], reject=True)
        save(work / "restart.json", dict(scope="private v44 SDK, same on-disk database",
             genesis=rpc("chain_getBlockHash", 0), parent=parent, height=chosen["height"],
             recoveredHash=chosen["hash"], rejectedSibling=sibling["hash"],
             afterRestartAcceptedExactBody=True, conflictingVoteError=conflict, expiredSiblingError=expired))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "work", "bin"):
        p.add_argument("--" + name, type=Path, required=True)
    args = p.parse_args()
    check(args.source.resolve(), args.work.resolve(), args.bin.resolve())
