"""Exercise a finalized v36 Quicknet grade across a scheduled v37 upgrade on a disposable chain."""

import argparse
import hashlib
import json
from pathlib import Path
import tempfile
import time

from sdk_docker import ROOT, docker
from sdk_graded_work import wait_for
from sdk_live_upgrade import active_receipt, docker as image_contents
from sdk_pq_lifecycle import CODE as V36_CODE, IMAGE as V36_IMAGE, run
from sdk_timed_grades import PULSE
from silt_timed_grades import open_grade, seal
from siltcli_checks.common import save_report

WASM = "/usr/local/share/silt/runtime.wasm"


def rehearsal(wallet, image):
    runtime = image_contents("run", "--rm", "--pull=never", "--network", "none", image, "cat", WASM, binary=True)
    code = "0x" + hashlib.blake2b(runtime, digest_size=32).hexdigest()
    encoded = docker("run", "--rm", "--pull=never", "--network", "none", image,
                     "silt-sdk-node", "encode-upgrade", "--runtime-wasm", WASM)
    wire = bytes.fromhex(encoded.removeprefix("0x"))
    assert wire.endswith(runtime)
    tx = "0x" + hashlib.blake2b(wire, digest_size=32).hexdigest()

    def exercise(chain, asset, netuid, validator, grade_key, relay_key):
        def send(key, call, **fields):
            return chain.send(key, {"Paid": {"fee": "Native", "call": {"Epoch": {call: dict(asset=asset, **fields)}}}})

        def q(name, at=None, **fields):
            return chain.query({name: dict(asset=asset, **fields)}, at)

        def brief(receipt):
            assert receipt["finalized"] and receipt["receipt"]["error"] is None
            return {k: receipt[k] for k in ("height", "block", "extrinsic_hash")}

        # Commit immediately after a settlement to leave almost two tempos for the upgrade and relay.
        participants = q("Neurons")
        operator = participants[2]["account"]
        assert participants[2]["hotkey"] == validator
        epoch = q("WeightCommitments", validator=operator)["policy"]["epoch"]
        wait_for(lambda: q("WeightCommitments", validator=operator)["policy"]["epoch"],
                 lambda current: current == epoch + 1, "start of the v36 commit window")
        fields = seal(chain.genesis, netuid, validator, [1], [65535], 0, PULSE["round"])
        committed = brief(send(grade_key, "CommitTimedWeights", **fields))
        pending = q("TimedGrade", committed["block"], operator=operator)
        assert pending["commit_hash"] == fields["commit_hash"] and pending["ciphertext"] == fields["ciphertext"]
        assert chain.call("state_getStorageHash", "0x3a636f6465", committed["block"]) == V36_CODE
        print("v36 Quicknet commitment finalized", committed["height"], flush=True)
        assert chain.call("author_submitExtrinsic", encoded) == tx
        marker = wait_for(lambda: active_receipt(chain.endpoint, chain.head()[1]), bool, "v37 active receipt")
        assert marker["oldVersion"] == 36 and marker["newVersion"] == 37 and marker["codeHash"] == code
        activated = chain.call("chain_getBlockHash", marker["height"])
        assert chain.call("state_getStorageHash", "0x3a636f6465", activated) == code
        assert q("TimedGrade", activated, operator=operator) == pending
        print("v37 activated with pending envelope", marker["height"], flush=True)
        plaintext = open_grade(chain.genesis, netuid, pending, PULSE["signature"])
        wait_for(lambda: q("WeightCommitments", validator=operator)["policy"]["epoch"],
                 lambda current: current == pending["reveal_epoch"], "legacy reveal window on v37")
        relay = brief(send(relay_key, "RelayTimedWeights", operator=operator, **plaintext))
        assert q("TimedGrade", relay["block"], operator=operator) is None
        assert not q("WeightCommitments", relay["block"], validator=operator)["commits"]
        row = q("SubnetEpoch", relay["block"])["members"][2]["weights"]
        assert row == [[1, 65535]]
        settlement = wait_for(lambda: q("SubnetEpoch")["last"],
                              lambda last: last and last["through"] > relay["height"], "post-reveal settlement")
        miner = bytes(participants[1]["account"])
        paid = next(income for account, income, _ in settlement["payouts"] if bytes(account) == miner)
        assert paid > 0 and committed["height"] < marker["height"] < relay["height"]
        return dict(scope="Disposable single-finality-validator upgrade with recorded Quicknet round",
                    genesis=chain.genesis, v36Image=V36_IMAGE, v37Image=image,
                    v36Code=V36_CODE, v37Code=code, v37WasmSha256=hashlib.sha256(runtime).hexdigest(),
                    quicknetRound=PULSE["round"], legacyCommit=committed,
                    pendingCommitHash=bytes(fields["commit_hash"]).hex(), pendingUnchangedAtUpgrade=True,
                    upgrade=dict(**marker, block=activated, extrinsic_hash=tx), relay=relay, weights=row,
                    settlement=dict(height=settlement["through"], block=chain.call("chain_getBlockHash", settlement["through"]),
                                    minerGrains=paid), pendingCleared=True)

    with tempfile.TemporaryDirectory(prefix="silt-grade-upgrade-") as tmp:
        home = Path(tmp).resolve()
        config = json.loads((ROOT / "packages/silt-testnet/sdk-testnet-spec.json").read_text())
        config.update(seats=1, min_signers=1, min_signing_stake=config["min_self_bond"],
                      difficulty=600_000, mining_start_ms=int(time.time() * 1000),
                      scheduled_upgrade=dict(code_hash=code, spec_version=37, earliest_height=1))
        raw = home / "v36-spec.json"
        raw.write_text(docker("run", "--rm", "--pull=never", "--network", "none", "-i", V36_IMAGE,
                              "silt-sdk-node", "build-spec", "--parameters", "/dev/stdin", "--runtime-wasm",
                              WASM, input_text=json.dumps(config)))
        return run(home, wallet, input_spec=raw, grade_upgrade=exercise)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--wallet", type=Path, required=True)
    parser.add_argument("--image", required=True, help="immutable v37 image ID")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if not args.image.startswith("sha256:"):
        parser.error("supply an immutable candidate image")
    save_report(args.output, rehearsal(args.wallet.resolve(), args.image))
