"""Read elected validator stashes and funded stake at one finalized block."""

from sdk_wallet import supports_sdk, MAX_RPC_RESPONSE_BYTES, local, normalize_hash, require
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
    height, block = chain.head(finalized=True)
    version = chain.call("state_getRuntimeVersion", block)
    require(version["specName"] == "silt-sdk" and supports_sdk(version["specVersion"]),
            "staking reads require Silt SDK runtime v10 through v27")
    return {"genesis": chain.genesis, "height": height, "block": block}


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
    return {**report, "phase": "PoS" if state["pos"] else "PoW", "validators": rows}


def withdrawable_grains(position, height):
    """Mirror staking::withdraw, including mature funds still securing the active committee."""
    queue = position["unlocking"]
    total = sum(amount for _, amount in queue)
    nominated = position["nomination"][0] if position["nomination"] else 0
    protected = max(0, position["active_exposure"] - position["bonded"] - nominated)
    require(total >= protected, "unbacked active election")
    mature = sum(amount for unlock, amount in queue if unlock <= height)
    return min(mature, total - protected)


def nomination_position(chain, account_hex):
    report = _snapshot(chain)
    account = normalize_hash(account_hex)[2:]
    height, block = report["height"], report["block"]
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
            "freeGrains": funds["free"], "selfBondGrains": stake["bonded"],
            "nominatedGrains": nominated, "targets": [_address(chain, bytes(t).hex()) for t in targets],
            "activeBackingGrains": stake["active_exposure"], "allocations": allocated,
            "unlocking": [{"height": h, "grains": g} for h, g in stake["unlocking"]],
            "withdrawableGrains": withdrawable_grains(stake, height)}


def format_validators(report):
    rows = report["validators"]
    lines = [f"Elected validators at finalized block {report['height']} ({report['phase']})"]
    if not rows:
        lines.append("No elected validators at this block.")
    for row in rows:
        availability = "open for nominations" if row["canNominate"] else "unavailable for nomination"
        lines.append(f"{row['address']}  {silt_amount(row['backingGrains'])} active backing  ({availability})")
        if row["signingAccount"] != row["account"]:
            lines.append(f"  Signing key   {row['signingAddress']}")
    return "\n".join(lines)


def format_position(report):
    lines = [f"Stake for {report['address']} at finalized block {report['height']}",
             f"Spendable        {silt_amount(report['freeGrains'])}",
             f"Self-bonded      {silt_amount(report['selfBondGrains'])}",
             f"Nominated        {silt_amount(report['nominatedGrains'])}"]
    for target in report["targets"]:
        lines.append(f"  Selected validator  {target}")
    lines.append(f"Active backing   {silt_amount(report['activeBackingGrains'])}")
    for row in report["allocations"]:
        lines.append(f"  {row['address']}  {silt_amount(row['backingGrains'])}")
    if report["nominatedGrains"] and not report["activeBackingGrains"]:
        lines.append("Your nomination can start earning when an election assigns it to a validator.")
    for row in report["unlocking"]:
        lines.append(f"Unlocking        {silt_amount(row['grains'])}  (matures at block {row['height']})")
    lines.append(f"Withdrawable     {silt_amount(report['withdrawableGrains'])}")
    mature = sum(row["grains"] for row in report["unlocking"] if row["height"] <= report["height"])
    if mature > report["withdrawableGrains"]:
        lines.append(f"Active backing still locks {silt_amount(mature - report['withdrawableGrains'])} of mature stake.")
    return "\n".join(lines)
