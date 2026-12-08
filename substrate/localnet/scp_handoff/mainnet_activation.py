"""Prepare an unsigned mainnet handoff plan from a verified archive and release build."""
import argparse
import json
import re
from pathlib import Path

from activation import CUTOFF, digest
from roster_commitment import bonded_founder, commitment

GENESIS = "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b"
FOUNDING_WASM = "80f62e066ccf3bf2b46de079f4d5c158e2a2d975fa6bfb80dc2339087e674dbc"
FIRST_LEGACY_ELECTION = 371_200
# Mainnet launch release: v45 consensus with closed SCP admission.
MAINNET_SCP_SPEC = 47


def prepare(build, history, founding, bridge_height):
    height = history["through"]
    if type(height) is not int or type(bridge_height) is not int or not (
        0 < height < bridge_height < FIRST_LEGACY_ELECTION
    ):
        raise ValueError("schedule a future bridge block after the checkpoint and before the legacy election")
    parent = history["bestPowHash"]
    if (history["genesis"] != GENESIS or history["blocksChecked"] != height + 1
            or not re.fullmatch("0x[0-9a-f]{64}", parent)
            or not re.fullmatch("[0-9a-f]{64}", history["canonicalHashSequenceSha256"])):
        raise ValueError("invalid mainnet archive checkpoint")
    if digest((build / "predecessor.wasm").read_bytes()) != FOUNDING_WASM:
        raise ValueError("unexpected predecessor runtime")
    roster = commitment(founding)
    return {
        "format": "silt-mainnet-scp-activation-plan-v1",
        "genesis": GENESIS, "checkpointHeight": height, "checkpointHash": parent,
        "historySha256": history["canonicalHashSequenceSha256"],
        "bridgeHeight": bridge_height, "lastPowHeight": CUTOFF, "firstScpHeight": CUTOFF + 1,
        "predecessorWasmSha256": FOUNDING_WASM, "foundingRosterCommitment": roster,
        "artifactSha256": {name: digest((build / name).read_bytes())
                           for name in ("bridge.wasm", "successor.wasm", "silt-sdk-node")},
    }


def transition_template(founding, bridge_height):
    if type(bridge_height) is not int or not 1 < bridge_height < FIRST_LEGACY_ELECTION:
        raise ValueError("choose a bridge block before the legacy election")
    return (bytes.fromhex(GENESIS[2:]) + (bridge_height - 1).to_bytes(4, "little")
            + bytes(32) + bytes.fromhex(FOUNDING_WASM) + bytes.fromhex(bonded_founder(founding)))


def bonded_plan(build, history, founding, bridge_height):
    """Read public runtime metadata from the same successor bytes committed in the plan."""
    import io
    import struct

    def section_size(stream):
        result = 0
        for i in range(5):
            b = stream.read(1)
            if not b:
                break
            result |= (b[0] & 127) << (7 * i)
            if b[0] < 128 and result < 2**32:
                return result
        raise ValueError("invalid Wasm section length")

    bonded_founder(founding)
    plan = prepare(build, history, founding, bridge_height)
    raw = (build / "successor.wasm").read_bytes()
    if digest(raw) != plan["artifactSha256"]["successor.wasm"]:
        raise ValueError("successor changed while checking the release")
    wasm = io.BytesIO(raw)
    if wasm.read(8) != b"\0asm\x01\0\0\0":
        raise ValueError("expected an uncompressed successor Wasm")
    versions = []
    while kind := wasm.read(1):
        size = section_size(wasm)
        if size > len(raw) - wasm.tell():
            raise ValueError("truncated Wasm section")
        if kind != b"\0":
            wasm.seek(size, 1)
            continue
        section = io.BytesIO(wasm.read(size))
        if section.read(section_size(section)) != b"runtime_version":
            continue
        def short_name():
            width = section.read(1)
            if not width or width[0] & 3:
                raise ValueError("invalid runtime name")
            return section.read(width[0] >> 2).decode("ascii")
        spec = short_name()
        short_name()
        numbers = section.read(12)
        if len(numbers) != 12:
            raise ValueError("missing runtime version")
        versions.append((spec, struct.unpack("<III", numbers)[1]))
    if versions != [("silt-pq", MAINNET_SCP_SPEC)]:
        raise ValueError(f"expected a public silt-pq v{MAINNET_SCP_SPEC} successor; private rehearsal artifacts cannot stage this upgrade")
    template = transition_template(founding, bridge_height)
    bridge = (build / "bridge.wasm").read_bytes()
    if digest(bridge) != plan["artifactSha256"]["bridge.wasm"]:
        raise ValueError("bridge changed while checking the release")
    if not bridge.startswith(b"\0asm\x01\0\0\0") or template not in bridge or raw not in bridge:
        raise ValueError("bridge does not embed the selected successor, founding key and activation height")
    plan["transitionTemplateSha256"] = digest(template)
    return dict(plan, successorRuntime={"specName":"silt-pq","specVersion":MAINNET_SCP_SPEC})


def load_founding_roster(path):
    record = json.loads(path.read_bytes())
    roster = {field: record[field] for field in ("threshold", "publicKeys")}
    commitment = bonded_founder(roster)
    if "rosterCommitment" in record and record["rosterCommitment"] != commitment:
        raise ValueError("founding public identity does not match its recorded roster commitment")
    return roster


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("build", "history", "roster"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--bridge-height", type=int, required=True)
    args = parser.parse_args()
    founding = load_founding_roster(args.roster)
    print(json.dumps(bonded_plan(args.build, json.loads(args.history.read_bytes()),
                             founding, args.bridge_height), indent=2))
