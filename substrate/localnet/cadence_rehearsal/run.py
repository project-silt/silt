"""Disposable four-seat host-pacing trial, using the normal finality observer and an issuance audit."""
import argparse
import hashlib
import json
from pathlib import Path
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import sdk_finality_timing as timing
from sdk_docker import REWARD, docker, require
from sdk_equal_votes import payout_block
from sdk_wallet import Chain
from silt_cli_status import Scale
from silt_nominations import elected_exposures

REVIEWED_WASM = "3b1b5153b8027c8d145068ceb52a472890484c381d846f8ea6ece5bb22d699fe"


def audit_phase(result, observer, parameters):
    chain = Chain(None, observer.endpoint, result["genesis"])
    previous = chain.call("chain_getBlockHash", result["blocks"][0]["height"] - 1)
    terminal = parameters["pow_blocks"]
    for entry in result["blocks"]:
        block, height = entry["block"], entry["height"]
        electorate = chain.call("chain_getHeader", previous)["parentHash"]
        exposure = elected_exposures(chain, electorate)
        owners = sorted({owner for covered in exposure.values() for owner in covered})
        paid = payout_block(chain, height, previous, owners)
        require(paid["block"] == block and len(owners) == parameters["seats"],
                "expected four self-backed validators in this fixture")
        # v31 holder::Query::Supply is SCALE variant zero; its answer starts with
        # variant zero followed by cumulative native PoW and NPoS issuance as u64s.
        supply = Scale(chain.call("state_call", "SiltApi_holder_query", "0x00", block))
        require(supply.number(1) == 0, "missing v31 native supply")
        pow_grains, pos_grains = supply.number(8), supply.number(8)
        require(pow_grains == terminal * REWARD and pos_grains == (height - terminal) * REWARD,
                f"wrong cumulative native issuance at height {height}")
        entry["economicAudit"] = dict(parent=previous, rewardedParentSigners=paid["signers"],
                                      creditsGrains=paid["paidGrains"], powIssuedGrains=pow_grains,
                                      posIssuedGrains=pos_grains)
        previous = block


def image_facts(tag):
    immutable = docker("image", "inspect", "--format", "{{.Id}}", tag)
    hashes = docker("run", "--rm", "--network", "none", "--pull=never", immutable, "sha256sum",
                    "/usr/local/bin/silt-sdk-node", "/usr/local/share/silt/runtime.wasm").splitlines()
    return dict(image=immutable, hostSha256=hashes[0].split()[0], wasmSha256=hashes[1].split()[0])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--control", default="silt-sdk:key-migration-v31-reviewed")
    parser.add_argument("--trial", default="silt-sdk:cadence-trial-v31")
    parser.add_argument("--shaper-image", default="silt-test:transport")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    control, trial = image_facts(args.control), image_facts(args.trial)
    require(control["hostSha256"] != trial["hostSha256"], "expected different validator binaries")
    require(control["wasmSha256"] == trial["wasmSha256"] == REVIEWED_WASM, "unexpected v31 runtime")
    args.image, args.seats, args.samples, args.poll = trial["image"], 4, 24, 0.05
    args.delay_ms, args.rpc_transport_output = 40, None
    with tempfile.TemporaryDirectory() as directory:
        report = timing.local(Path(directory), args, audit_phase)
    report.update(control=control, trial=trial, hostSource="eecde9610978361151379075625f3e2d9c1082b1",
                  pacerSha256=hashlib.sha256((HERE/"cadence_trial.rs").read_bytes()).hexdigest(),
                  stockObserverReceipt="../verified-sdk-v31-best-finality.json")
    with args.output.open("x", encoding="utf-8") as output:
        output.write(json.dumps(report, indent=2)+"\n")


if __name__ == "__main__":
    main()
