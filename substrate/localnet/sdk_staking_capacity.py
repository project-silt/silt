"""Check whether a finalized Silt SDK state fits the v20 testnet staking population."""
import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "clients"))
from sdk_custody import finalized_ancestor, rows
from sdk_wallet import Chain, extrinsic_bytes, local, require, supports_sdk
from silt_cli_status import consensus, launch_params
from silt_nominations import elected_exposures

LIMIT = 1024
# FRAME Twox128(pallet) ++ Twox128(storage); outgoing maps use Twox64Concat(u32).
REWARD_ACCOUNTS = "0xb2e33f60c174ac12e7b4c0ddbb3d5f58eab1fe5514ae1a354ac91af067330a96"
OUTGOING = "0x0b85653898b789620cc45122abc307c71f84b6847ccf9770fa72c63c1ee64bce"
OUTGOING_COUNT = "0x0b85653898b789620cc45122abc307c73abfdee86120eb52ffeb2769d6145e6a"


def count_storage(chain, key, block):
    wire = chain.call("state_getStorage", key, block)
    if wire is None:
        return 0
    value = extrinsic_bytes(wire)
    require(len(value) == 8, "invalid reward-recipient counter")
    return int.from_bytes(value, "little")


def exposure_count(chain, at):
    return len(set().union(*(row.keys() for row in elected_exposures(chain, at).values())))


def preflight(endpoint, genesis, decoder, selected_height=None):
    chain = Chain("", endpoint, genesis)
    height, block, header = finalized_ancestor(endpoint, selected_height)
    version = chain.call("state_getRuntimeVersion", block)
    spec = version["specVersion"]
    require(version["specName"] == "silt-sdk" and supports_sdk(spec), "unsupported Silt SDK")
    prefixes = local(decoder, "prefixes")
    def count_funded(name):
        return sum(value > 0 for value in rows(endpoint, block, decoder, name, prefixes[name], spec))
    candidates = count_funded("Silt.Bonds")
    nominators = count_funded("Silt.Nominees")
    positions = candidates + nominators
    seats = launch_params(chain, block)["seats"]
    state = consensus(chain, block)
    active = exposure_count(chain, block)
    if spec >= 12:
        require(active == count_storage(chain, REWARD_ACCOUNTS, block),
                "active reward count differs from its allocations")

    def outgoing_keys(prefix):
        keys = chain.call("state_getKeysPaged", prefix, 3, None, block)
        require(len(keys) <= 2 and keys == sorted(set(keys)) and
                all(k.startswith(prefix) and len(k) == len(prefix) + 24 for k in keys),
                "unexpected number or encoding of outgoing elections")
        return {k[len(prefix):] for k in keys}
    outgoing = {}
    keys = outgoing_keys(OUTGOING)
    require(keys == outgoing_keys(OUTGOING_COUNT), "outgoing exposure/counter keys differ")
    for suffix in keys:
        close = int.from_bytes(bytes.fromhex(suffix[-8:]), "little")
        require(1 <= close <= height and height - close <= 1, "unexpected outgoing election height")
        # At rotation the runtime persists the parent's elected allocations before
        # installing the next committee. Follow the pinned header's ancestry.
        ancestor = header["parentHash"]
        if close != height:
            ancestor = chain.call("chain_getHeader", ancestor)["parentHash"]
        require(ancestor == chain.call("chain_getBlockHash", close - 1), "outgoing ancestry mismatch")
        owners = exposure_count(chain, ancestor)
        require(count_storage(chain, OUTGOING_COUNT + suffix, block) == owners,
                "outgoing reward count differs from the outgoing election")
        outgoing[close] = owners
    required_seats = max(0, state["minSigners"] - candidates) if not state["pos"] else 0
    within = max(positions + required_seats, active, *outgoing.values()) <= LIMIT
    return dict(genesis=chain.genesis, height=height, block=block, stateRoot=header["stateRoot"],
                sdk=spec, testnetPositionLimit=LIMIT, configuredSeats=seats, fundedCandidates=candidates,
                fundedNominations=nominators, fundedPositions=positions, activeRewardRecipients=active,
                outgoingRewardRecipients=outgoing, slotsNeededForMinimumFoundingSigners=required_seats,
                withinV20PopulationBounds=within)


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--rpc", required=True)
    args.add_argument("--genesis", required=True, help="expected chain genesis hash")
    args.add_argument("--decoder", default="silt-custody")
    args.add_argument("--height", type=int, help="finalized height; defaults to the current finalized head")
    opts = args.parse_args()
    report = preflight(opts.rpc, opts.genesis, opts.decoder, opts.height)
    print(json.dumps(report, indent=2))
    sys.exit(0 if report["withinV20PopulationBounds"] else 1)
