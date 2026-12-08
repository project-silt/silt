"""Read elected validator stashes and funded stake at one finalized block."""

from decimal import Decimal
from sdk_wallet import (scp_wallet_state, DELEGATION_POOLS, MAX_RPC_RESPONSE_BYTES, blake2_concat, is_subnet_symbol,
                        iter_storage_keys, is_scp_runtime, local, normalize_hash, require, storage_values, supports_runtime)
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
    require(not is_scp_runtime(version),
            "SILT staking and nominations are closed on this chain. Use siltcli status to see a seat bond.")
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
    if report["specVersion"] >= 39:
        version = {"specName":"silt-scp-lab","specVersion":report["specVersion"]}
        if scp_wallet_state(chain,version,block,bytes(32))["active"]:
            return {**report, "phase":"SCP", "signingRule":"authorizedQuorum",
                    "note":"Use the agreed SCP quorum file to identify finality validators. Subnet validators are listed under subnet validators."}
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


def nomination_position(chain, account_hex, report=None):
    report = _snapshot(chain) if report is None else report
    account = normalize_hash(account_hex)[2:]
    height, block = report["height"], report["block"]
    immediate = instant_exits(chain, block, report["specVersion"])
    if report["specVersion"] >= 39:
        version = {"specName":"silt-scp-lab","specVersion":report["specVersion"]}
        scp = scp_wallet_state(chain,version,block,bytes.fromhex(account))
        if scp["active"]:
            funds = _funds(chain,account,block)
            stake = funds["stake"]
            return {**report,"account":account,"address":_address(chain,account),"phase":"SCP",
                    "freeGrains":funds["free"],"selfBondGrains":stake["bonded"],
                    "nominatedGrains":stake["nomination"][0] if stake["nomination"] else 0,
                    "withdrawableGrains":withdrawable_grains(stake,height,immediate),
                    **({"attendanceBondedAt":scp["bonded_at"]} if report["specVersion"] >= 41 else {})}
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


# SiltDelegation.Members and MemberSharesV2 use the same double-map key encoding.
_MEMBER_LAYOUTS = ("0x103ee8456b2bd0d2bfa2115482b2ddc4ba7fb8745735dc3be2a2c61a72c39e78",
                   "0x103ee8456b2bd0d2bfa2115482b2ddc44eb78a976cf77ed948496f0d548b9042")


def _owned_subnet_positions(chain, holders, block, spec):
    # Page the smaller validator ledger directory. Probe only the requested holders' entries.
    layouts = _MEMBER_LAYOUTS if spec >= 25 else _MEMBER_LAYOUTS[:1]
    for page in iter_storage_keys(chain.call, block, "SiltDelegation.Pools", DELEGATION_POOLS):
        pools = []
        for key in page:
            suffix = bytes.fromhex(key[len(DELEGATION_POOLS):])
            asset_key, operator_key = suffix[:-48], suffix[-48:]
            asset = asset_key[17:]
            require(2 <= len(asset) <= 12 and asset_key == blake2_concat(bytes([len(asset) << 2]) + asset)
                    and is_subnet_symbol(asset.decode("ascii")), "invalid staking ledger asset")
            operator = operator_key[16:]
            require(len(operator) == 32 and operator_key == blake2_concat(operator), "invalid validator ledger key")
            pools.append((asset_key, asset, operator))
        for holder in holders:
            keys = {layout + (asset_key + blake2_concat(operator + holder)).hex(): (asset, operator)
                    for asset_key, asset, operator in pools for layout in layouts}
            rows = storage_values(chain.call, block, "subnet stake positions", list(keys), optional=True)
            seen = set()
            for key, value in rows:
                if value is None:
                    continue
                asset, operator = keys[key]
                require((asset, operator) not in seen, "duplicate stake position during migration")
                seen.add((asset, operator))
                position = chain.query({"SubnetPosition": dict(asset=list(asset), validator=list(operator),
                                                               holder=list(holder))}, block)
                if int(position["shares"]) > 0:
                    yield holder, asset, operator, position["stake"]


def _stake_market(chain, asset, block, spec):
    base = {"asset": list(asset)}
    lot = chain.query({"Subnet": base}, block)["subnet"]["lot_size"]
    require(lot > 0, "invalid market lot")
    if spec >= 22:
        bids = chain.query({"BookPage": dict(base, side="Buy", after=None, limit=1)}, block)["orders"]
    else:
        bids = chain.query({"Book": base}, block)["bids"]
    directory = (chain.query({"Neurons": base}, block) or []) if spec >= 16 else []
    return (chain.query({"Netuid": base}, block) if spec >= 16 else None, lot,
            bids[0]["price"] if bids else None, {bytes(row["account"]): row for row in directory})


def stake_listing(chain, identities):
    snapshot = _snapshot(chain)
    block, spec = snapshot["block"], snapshot["specVersion"]
    wallets = {bytes.fromhex(identity["account"]): identity for identity in identities}
    reports = {holder: nomination_position(chain, holder.hex(), snapshot) for holder in wallets}
    markets, positions = {}, []
    if wallets:
        for holder, asset, operator, stake in _owned_subnet_positions(chain, wallets, block, spec):
            if asset not in markets:
                markets[asset] = _stake_market(chain, asset, block, spec)
            netuid, lot, best_bid, directory = markets[asset]
            member = directory.get(operator, {})
            hotkey = bytes(member.get("hot_public") or member.get("hotkey") or operator)
            symbol = asset.decode("ascii")
            positions.append(dict(netuid=netuid, symbol=symbol, coldkey=wallets[holder]["address"],
                                  hotkey=_address(chain, hotkey.hex()), operator=_address(chain, operator.hex()),
                                  stakeGrains=stake, registered=bool(member) if spec >= 16 else None,
                                  bestBidValueGrains=stake * best_bid // lot if best_bid is not None else None))
    positions.sort(key=lambda row: (row["coldkey"], row["netuid"] or 0, row["symbol"], row["hotkey"]))
    return dict(**snapshot, wallets=[dict(**report, name=wallets[holder].get("name")) for holder, report in reports.items()],
                positions=positions)


def format_stake_listing(report, show_dust=False):
    lines = []
    for wallet in report["wallets"]:
        lines.append(format_position(wallet))
        rows = [r for r in report["positions"] if r["coldkey"] == wallet["address"]]
        if not rows:
            lines.append("No subnet stake.")
        hidden = 0
        for symbol in dict.fromkeys(r["symbol"] for r in rows):
            group = [r for r in rows if r["symbol"] == symbol]
            visible = [r for r in group if show_dust or r["bestBidValueGrains"] is None or r["bestBidValueGrains"] >= 1_000_000]
            hidden += len(group) - len(visible)
            if visible:
                amount = Decimal(sum(r["stakeGrains"] for r in group)) / 10**9
                netuid = group[0]["netuid"]
                lines.append(f"Subnet {netuid}  {amount:f} {symbol}" if netuid is not None else f"Subnet stake  {amount:f} {symbol}")
                for row in visible:
                    status = "  (unregistered)" if row["registered"] is False else ""
                    lines.append(f"  {row['hotkey']}  {Decimal(row['stakeGrains']) / 10**9:f} {symbol}{status}")
        if hidden:
            lines.append(f"{hidden} small position(s) below 0.001 SILT at the best bid. Use --dust to show them.")
    return "\n".join(lines) or "No local wallets."


def format_validators(report):
    if report.get("signingRule") == "authorizedQuorum":
        return report["note"]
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
    if report.get("phase") == "SCP":
        lines = [f"SCP account {report['address']} at block {report['height']}", f"Free balance  {silt_amount(report['freeGrains'])}"]
        if "attendanceBondedAt" in report:
            bonded = report["attendanceBondedAt"]
            lines.append(f"Attendance bonded at block {bonded}" if bonded is not None else "Attendance  Not enrolled")
        for key, label in (("selfBondGrains","Legacy bond"),("nominatedGrains","Legacy nomination"),("withdrawableGrains","Available to collect")):
            if report[key]: lines.append(f"{label}  {silt_amount(report[key])}")
        return "\n".join(lines)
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
