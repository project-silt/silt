"""Read elected validator stashes and funded stake at one finalized block."""

from sdk_wallet import supports_runtime, MAX_RPC_RESPONSE_BYTES, local, normalize_hash, require
from silt_cli_status import Scale, consensus, silt_amount

# FRAME storage key: twox_128("Silt") ++ twox_128("Elected").
ELECTED_KEY = "0x0934b225d29c10c315cd2a2b1fea992b695a95f137c9dd8cea012412fe7d816d"


def elected_exposures(chain, block):
    """The v10 SCALE map of validator stash -> contributing account -> allocated grains."""
    wire = chain.call("state_getStorage", ELECTED_KEY, block)
    if wire is None:
        return {}
    # A storage map can exceed the extrinsic limit. Its hex representation must
    # still fit in the RPC client's 8 MiB limit including the JSON envelope.
    data = Scale(wire, byte_limit=MAX_RPC_RESPONSE_BYTES // 2)
    elected = {}
    for _ in range(data.length(64)):
        stash = data.take(32).hex()
        require(stash not in elected, "repeated elected validator stash")
        owners = {}
        # Each entry consumes an AccountId32 and a u64. Bound the count by the actual payload.
        for _ in range(data.length((len(data.data) - data.offset) // 40)):
            owner, grains = data.take(32).hex(), data.number(8)
            require(owner not in owners and grains > 0, "invalid elected allocation")
            owners[owner] = grains
        require(owners, "elected validator has no backing")
        elected[stash] = owners
    data.finish()
    return elected


def _snapshot(chain):
    final_height, final_block = chain.head(finalized=True)
    best_height, best_block = chain.head(finalized=False)
    height, block = final_height, final_block
    if best_height > final_height and not consensus(chain, final_block)["pos"]:
        if not consensus(chain, best_block)["pos"]:
            height, block = best_height, best_block
    version = chain.call("state_getRuntimeVersion", block)
    require(supports_runtime(version),
            "unsupported Silt runtime for staking reads")
    return {"genesis": chain.genesis, "height": height, "block": block, "finalized": block == final_block,
            "specVersion": version["specVersion"]}


def _funds(chain, account, block):
    return chain.query({"Account": {"account": list(bytes.fromhex(account))}}, block)


def _address(chain, account):
    return local(chain.wallet, "decode-address", account)["address"]


def validators(chain):
    report = _snapshot(chain)
    block = report["block"]
    state = consensus(chain, block)
    rows = []
    for account, owners in elected_exposures(chain, block).items():
        stake = _funds(chain, account, block)["stake"]
        signer = bytes(stake["signing_key"]).hex()
        address = _address(chain, account)
        rows.append({"account": account, "address": address, "signingAccount": signer,
                     "signingAddress": address if signer == account else _address(chain, signer),
                     "selfBondGrains": stake["bonded"], "backingGrains": sum(owners.values()),
                     "canNominate": stake["bonded"] > 0 and stake["suspended_until_generation"] is None})
    signers = {row["signingAccount"]: row["backingGrains"] for row in rows}
    require(len(signers) == len(rows) and signers == state["committee"],
            "elected allocations disagree with the signing committee")
    equal = False
    if report["specVersion"] >= 30:
        wire = chain.call("state_call", "SiltFinalityApi_equal_votes", "0x", block)
        require(wire in ("0x00", "0x01"), "invalid checkpoint voting rule from node")
        equal = wire == "0x01"
    for row in rows:
        row["voteWeight"] = 1 if equal else row["backingGrains"]
    return {**report, "phase": "PoS" if state["pos"] else "PoW", "validators": rows,
            "signingRule": "equalSeats" if equal else "stakeWeighted",
            "totalVoteWeight": sum(row["voteWeight"] for row in rows)}


def instant_exits(chain, block, version):
    if version < 29:
        return False
    flag = chain.call("state_call", "SiltStakeExitApi_active", "0x", block)
    require(flag in ("0x00", "0x01"), "invalid native SILT unstaking status from node")
    return flag == "0x01"


def withdrawable_grains(position, height, immediate=False):
    """Amount of already queued principal that one collection can release."""
    queue = position["unlocking"]
    total = sum(amount for _, amount in queue)
    if immediate:
        return total
    nominated = position["nomination"][0] if position["nomination"] else 0
    protected = max(0, position["active_exposure"] - position["bonded"] - nominated)
    require(total >= protected, "unbacked active election")
    mature = sum(amount for unlock, amount in queue if unlock <= height)
    return min(mature, total - protected)


def nomination_position(chain, account_hex):
    report = _snapshot(chain)
    account = normalize_hash(account_hex)[2:]
    height, block = report["height"], report["block"]
    immediate = instant_exits(chain, block, report["specVersion"])
    payee = (chain.query({"StakePayee": {"account": list(bytes.fromhex(account))}}, block)
             if report["specVersion"] >= 34 else "Free")
    require(payee in ("Free", "Staked"), "unknown staking reward destination")
    funds = _funds(chain, account, block)
    stake = funds["stake"]
    nominated, targets = stake["nomination"] or (0, [])
    allocated = []
    for validator, owners in elected_exposures(chain, block).items():
        if account in owners:
            allocated.append({"account": validator, "address": _address(chain, validator),
                              "backingGrains": owners[account]})
    require(sum(row["backingGrains"] for row in allocated) == stake["active_exposure"],
            "elected allocations disagree with account exposure")
    return {**report, "account": account, "address": _address(chain, account),
            "freeGrains": funds["free"], "selfBondGrains": stake["bonded"], "rewardDestination": payee,
            "nominatedGrains": nominated, "targets": [_address(chain, bytes(t).hex()) for t in targets],
            "activeBackingGrains": stake["active_exposure"], "allocations": allocated,
            "unlocking": [{"height": h, "grains": g} for h, g in stake["unlocking"]],
            "instantExitActive": immediate, "withdrawableGrains": withdrawable_grains(stake, height, immediate)}


def format_validators(report):
    rows = report["validators"]
    status = "finalized" if report["finalized"] else "provisional PoW"
    lines = [f"Elected validators at {status} block {report['height']} ({report['phase']})"]
    if not rows:
        lines.append("No elected validators at this block.")
    for row in rows:
        availability = "open for nominations" if row["canNominate"] else "unavailable for nomination"
        if report["signingRule"] == "equalSeats":
            votes = f"1 of {report['totalVoteWeight']} signing votes"
        else:
            votes = f"{row['voteWeight'] * 100 / report['totalVoteWeight']:.2f}% of signing power"
        lines.append(f"{row['address']}  {silt_amount(row['backingGrains'])} active backing  ·  {votes}  ({availability})")
        if row["signingAccount"] != row["account"]:
            lines.append(f"  Signing key   {row['signingAddress']}")
    return "\n".join(lines)


def format_position(report):
    status = "finalized" if report["finalized"] else "provisional PoW"
    lines = [f"Stake for {report['address']} at {status} block {report['height']}",
             f"Free balance     {silt_amount(report['freeGrains'])}",
             f"Self-bonded      {silt_amount(report['selfBondGrains'])}",
             f"Nominated        {silt_amount(report['nominatedGrains'])}"]
    lines.append("Staking rewards  " + ("Automatically restake" if report.get("rewardDestination") == "Staked" else "Free balance"))
    for target in report["targets"]:
        lines.append(f"  Selected validator  {target}")
    lines.append(f"Election backing {silt_amount(report['activeBackingGrains'])}")
    for row in report["allocations"]:
        lines.append(f"  {row['address']}  {silt_amount(row['backingGrains'])}")
    if report["nominatedGrains"] and not report["activeBackingGrains"]:
        lines.append("Your nomination can start earning when an election assigns it to a validator.")
    if report["instantExitActive"]:
        lines.append("Unstaked nominations return to your free balance in the same transaction.")
        if report["unlocking"]:
            lines.append(f"Previously queued SILT available to collect  {silt_amount(report['withdrawableGrains'])}")
        return "\n".join(lines)
    for row in report["unlocking"]:
        lines.append(f"Unlocking        {silt_amount(row['grains'])}  (matures at block {row['height']})")
    lines.append(f"Withdrawable     {silt_amount(report['withdrawableGrains'])}")
    mature = sum(row["grains"] for row in report["unlocking"] if row["height"] <= report["height"])
    if mature > report["withdrawableGrains"]:
        lines.append(f"Active backing still locks {silt_amount(mature - report['withdrawableGrains'])} of mature stake.")
    return "\n".join(lines)
