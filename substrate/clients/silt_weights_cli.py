"""The validator's weights set command, with the subnet's active grading policy."""
import hashlib
import json
import math
from pathlib import Path

from sdk_wallet import PQ_SPEC_NAMES, check_targets, require, supports_runtime, uid_limits
from silt_cli_status import Scale
from silt_subtensor import mechanism_state, resolve
from silt_weight_commits import compact, effective_hotkey, manual_weight_call, save_reveal, weight_hash

U16_MAX = 65535
# FRAME twox_128("SiltEpochs") ++ twox_128("GradeUpdates").
GRADE_UPDATES = "0x7e05df61b7eb3068c9ec1d4b40971220979d8a1d6644f2e3304ba1dcf14ad49a"


def arguments(parser, execution_options):
    weights = parser.add_parser("weights", help="set validator weights for subnet miners")
    group = weights.add_subparsers(dest="op", title="validator actions", metavar="ACTION")
    set_row = group.add_parser("set", help="score miner UIDs with the registered work key")
    set_row.set_defaults(command="subnet", op="weights", weights_command=True, ticker=None,
                         fee_grant=None, fee_book=None, max_fee_tokens=None, min_fee_price=None)
    set_row.add_argument("--netuid", required=True, type=int, help="subnet ID")
    set_row.add_argument("--uids", help="comma-separated miner UIDs in the same order as --weights")
    set_row.add_argument("--weights", dest="relative_weights", help="comma-separated relative weights")
    set_row.add_argument("--weights-file", type=Path, help="JSON object mapping miner UIDs to weights")
    set_row.add_argument("--save-reveal", type=Path, help="create a new private reveal file for a protected Silt subnet, including during preview")
    set_row.add_argument("--raw-u16", action="store_true", help="preserve exact integer weights on Null subnets")
    set_row.add_argument("--mechid", "--mechanism", type=int, dest="mechanism", default=0, help="mechanism index")
    set_row.add_argument("--version-key", type=int, default=0, help="subnet weights version")
    set_row.add_argument("--wallet-hotkey", "--wallet.hotkey", "-H", help="local work key (default: default)")
    set_row.add_argument("--for-hotkey", help="grade for the validator that appointed this work key on this mechanism")
    execution_options(set_row)
    delegates = group.add_parser("delegate", help="inspect or change a hotkey's grading authority on one mechanism")
    delegates.set_defaults(delegate_menu=delegates)
    operations = delegates.add_subparsers(dest="delegate_action", metavar="ACTION")
    for name, help_text in (("show", "inspect the finalized grant"), ("set", "grant or replace the delegate"),
                            ("revoke", "remove this mechanism's delegate")):
        op = operations.add_parser(name, help=help_text)
        op.set_defaults(command="subnet", delegate_menu=None, op="show-weight-delegate" if name == "show" else "set-weight-delegate",
                        fee_grant=None, fee_book=None, max_fee_tokens=None, min_fee_price=None)
        op.add_argument("--netuid", required=True, type=int)
        op.add_argument("--mechid", "--mechanism", type=int, dest="mechanism", default=0)
        op.add_argument("--wallet-hotkey", "--wallet.hotkey", "-H", help="local validator work key")
        if name == "show":
            op.add_argument("--hotkey", help="validator work address (defaults to your selected work key)")
        else:
            if name == "set":
                op.add_argument("--delegate", required=True, help="Silt work address to authorize on this mechanism")
            execution_options(op)


def _object(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "duplicate UID in weights object")
    return obj


def inputs(uids, weights, weights_file=None):
    if weights_file is not None:
        require(uids is None and weights is None, "choose --weights-file or --uids and --weights")
        with Path(weights_file).open("rb") as source:
            contents = source.read(65537)
        require(len(contents) <= 65536, "weights file exceeds 64 KiB")
        weights = json.loads(contents, object_pairs_hook=_object)
        require(isinstance(weights, dict), "weights file must contain a JSON object mapping UIDs to weights")
    if isinstance(weights, str) and weights.lstrip().startswith("{"):
        weights = json.loads(weights, object_pairs_hook=_object)
    if isinstance(weights, dict):
        require(uids is None, "omit --uids when using a UID-to-weight object")
        ordered = sorted((int(uid), value) for uid, value in weights.items())
        uids, weights = [uid for uid, _ in ordered], [value for _, value in ordered]
    else:
        require(uids is not None and weights is not None, "provide --uids and --weights, or --weights-file")
        if isinstance(uids, str):
            uids = [int(part) for part in uids.split(",") if part.strip()]
        if isinstance(weights, str):
            weights = [part for part in weights.split(",") if part.strip()]
    require(len(uids) == len(weights), "UIDs and weights must have equal lengths")
    require(all(type(uid) is int and 0 <= uid <= U16_MAX for uid in uids), "UIDs must be integers in 0..65535")
    require(len(uids) == len(set(uids)), "duplicate UID in weights")
    require(all(isinstance(v, (str, float, int)) and not isinstance(v, bool) for v in weights),
            "weights must be numbers")
    numbers = [float(v) for v in weights]
    require(all(math.isfinite(v) and v >= 0 for v in numbers), "weights must be finite and nonnegative")
    require(any(numbers), "all weights are zero; nothing to set")
    return list(uids), numbers


def conform(uids, values, own_uid, limits, raw=False):
    """Max-upscale to u16 as in the SDK, preserving an explicitly raw Null row."""
    single_self = [uid for uid, value in zip(uids, values) if value > 0] == [own_uid]
    maximum = limits["max_weights_limit"]
    if raw:
        require(all(v.is_integer() and v <= U16_MAX for v in values), "raw weights must be integers in 0..65535")
        quantized = [int(v) for v in values]
    else:
        scaled = list(values)
        if not single_self and maximum < U16_MAX:
            fraction = maximum / U16_MAX
            total = sum(scaled)
            if not math.isfinite(total):
                peak = max(scaled)
                scaled = [v / peak for v in scaled]
                total = sum(scaled)
            if len(scaled) * fraction <= 1:
                scaled = [1.0 / len(scaled)] * len(scaled)
            elif max(scaled) / total <= fraction:
                scaled = [v / total for v in scaled]
            else:
                # Match the SDK's cutoff (including its epsilon) before max-upscaling.
                shares = sorted(v / total for v in scaled)
                cumulative = 0.0
                cutoff_sum = 0.0
                count = 0
                for index, share in enumerate(shares):
                    cumulative += share
                    tail = len(shares) - index - 1
                    if share / (tail * share + cumulative + 1e-7) < fraction:
                        count += 1
                        cutoff_sum = cumulative
                divisor = 1 - fraction * (len(values) - count)
                require(divisor > 0, "too few nonzero weights to satisfy the maximum per-UID share")
                cutoff = (fraction * cutoff_sum - 1e-7) / divisor * total
                require(cutoff > 0, "too few nonzero weights to satisfy the maximum per-UID share")
                clipped = [min(weight, cutoff) for weight in scaled]
                clipped_total = sum(clipped)
                scaled = [v / clipped_total for v in clipped]
        peak = max(scaled)
        exact = [value / peak * U16_MAX for value in scaled]
        quantized = [round(value) for value in exact]
        if not single_self and max(quantized) * U16_MAX > sum(quantized) * maximum:
            # The SDK's independent rounding can exceed a feasible cap by a few ticks.
            # Keep the peak and zero targets; distribute the minimum missing units.
            live = sum(v > 0 for v in quantized)
            require(live * maximum >= U16_MAX, "too few nonzero weights to satisfy the maximum per-UID share")
            deficit = (U16_MAX**2 + maximum - 1) // maximum - sum(quantized)
            while deficit:
                candidates = sorted((i for i, v in enumerate(quantized) if 0 < v < U16_MAX),
                                    key=lambda i: exact[i] - quantized[i], reverse=True)
                require(candidates, "no remaining target can absorb the weight rounding adjustment")
                for index in candidates[:deficit]:
                    quantized[index] += 1
                deficit -= min(deficit, len(candidates))
    row = [(uid, v) for uid, v in zip(uids, quantized) if v]
    require(row, "all weights are zero; nothing to set")
    if len(row) != 1 or row[0][0] != own_uid:
        require(sum(uid != U16_MAX for uid, _ in row) >= limits["min_allowed_weights"],
                "too few nonzero weights for registered UIDs to satisfy this subnet's minimum")
        require(max(quantized) * U16_MAX <= sum(quantized) * maximum,
                "quantized weights exceed the subnet maximum share; adjust the weights or add a target")
    return row


def last_submission(chain, asset, operator, mechanism, block):
    def concat(value):
        return hashlib.blake2b(value, digest_size=16).digest() + value
    suffix = concat(compact(len(asset)) + bytes(asset)) + concat(bytes(operator))
    wire = chain.call("state_getStorage", GRADE_UPDATES + suffix.hex(), block)
    if wire is None:
        return None
    data = Scale(wire)
    updates = {data.number(1): data.number(4) for _ in range(data.length(256))}
    data.finish()
    return updates.get(mechanism)


def grading_member(chain, asset, netuid, signer, mechanism, block, version):
    neuron = next((n for n in chain.query({"Neurons": {"asset": asset}}, block) or []
                   if n.get("hotkey", n["account"]) == signer), None)
    require(neuron is not None, f"the signing hotkey is not registered on subnet {netuid}")
    epoch = mechanism_state(chain, asset, block, mechanism, version["specVersion"])
    member = epoch["members"][neuron["uid"]]
    if not member["permitted"]:
        owner = None
        if supports_runtime(version, 36) and epoch["config"]["mode"] != "Null":
            owner = chain.query({"SubnetOwnerHotkey": {"netuid": netuid}}, block)
        require(owner and owner["uid"] == neuron["uid"] and owner["hotkey"] == signer,
                f"UID {neuron['uid']} has no validator permit for mechanism {mechanism} on subnet {netuid}. "
                f"Check permits after the next election with siltcli subnet metagraph --netuid {netuid} --mechanism {mechanism}.")
    return neuron, epoch


def build(args, chain, own, key, height, block, version):
    from silt_subnet import weight_commitments
    from silt_timed_grades import encrypted_submission

    require(supports_runtime(version, 18), "automatic weights submission requires Silt runtime v18 or later")
    require(type(args.netuid) is int and 0 < args.netuid < 2**64, "provide a positive --netuid")
    require(0 <= args.version_key < 2**64, "version key must be an unsigned 64-bit integer")
    uids, values = inputs(args.uids, args.relative_weights, args.weights_file)
    asset, _ = resolve(chain, args.netuid, block)
    args.ticker = asset
    base = {"asset": asset}
    mechanism = args.mechanism
    target = effective_hotkey(chain, asset, mechanism, list(bytes.fromhex(own)), args.for_hotkey, block, version)
    neuron, epoch = grading_member(chain, asset, args.netuid, target, mechanism, block, version)
    limits = chain.query({"GradePolicy": base}, block)["active"]
    occupied = sum(member is not None for member in epoch["members"])
    limits = {**limits, "min_allowed_weights": min(occupied, limits["min_allowed_weights"])}
    if limits["weights_rate_limit"]:
        previous = last_submission(chain, asset, neuron["account"], mechanism, block)
        if previous is not None:
            due = previous + limits["weights_rate_limit"]
            require(height + 1 >= due, f"weights cooldown: eligible at block {due} (finalized block {height})")
    minimum = chain.query({"WeightsVersion": base}, block)["minimum"]
    require(args.version_key >= minimum, f"weights version is below the subnet minimum of {minimum}")
    require(not args.raw_u16 or epoch["config"]["mode"] == "Null", "--raw-u16 requires Null consensus")
    row = conform(uids, values, neuron["uid"], limits, args.raw_u16)
    targets, weights = map(list, zip(*row))
    check_targets(targets, uid_limits(chain, asset, block, version["specVersion"])["current"])
    require(all(uid == U16_MAX or uid < len(epoch["members"]) and epoch["members"][uid] is not None
                for uid in targets), "a target UID is not registered on this subnet")
    policy = weight_commitments(chain, base, neuron["account"], mechanism, block)["policy"]
    args.weight_summary = {"netuid": args.netuid, "validator_uid": neuron["uid"], "mechanism": mechanism,
                           "targets": len(targets), "mode": "timelocked" if policy["period"] else "public"}
    if policy["period"] and version["specName"] in PQ_SPEC_NAMES:
        require(args.save_reveal, "protected grading requires --save-reveal PATH to a new private file. "
                "Reveal it during the scheduled epoch with subnet reveal-weights TICKER --reveal-file PATH using the same work key and mechanism.")
        require(policy.get("pending") is None, "wait for the scheduled reveal-period change before committing")
        fields = save_reveal(args.save_reveal, bytes(target), targets, weights, args.version_key)
        args.weight_summary.update(mode="committed", reveal_file=str(args.save_reveal))
        payload = {"commit_hash": list(weight_hash(args.netuid, fields, mechanism))}
        name, fields = manual_weight_call("Commit", payload, mechanism, target if args.for_hotkey else None)
        return {name: {**base, **fields}}
    require(args.save_reveal is None, "--save-reveal requires an active commit/reveal period on silt-pq")
    if policy["period"]:
        fields = encrypted_submission(chain, asset, key, targets, weights, args.version_key,
                                      height, block, mechanism, policy)
        args.weight_summary["reveal_round"] = fields["round"]
        if mechanism:
            return {"MechanismGrade": dict(base, mechanism=mechanism, grade={"Timed": fields})}
        return {"CommitTimedWeights": dict(base, **fields)}
    if args.for_hotkey:
        return {"SetMechanismWeightsFor": dict(base, mechanism=mechanism, hotkey=target, weights=row,
                                               version_key=args.version_key)}
    if mechanism:
        return {"SetMechanismWeights": dict(base, mechanism=mechanism, weights=row, version_key=args.version_key)}
    if args.version_key:
        return {"SetWeightsVersioned": dict(base, weights=row, version_key=args.version_key)}
    return {"SetWeights": dict(base, weights=row)}
