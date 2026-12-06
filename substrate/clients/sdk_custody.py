"""Reconcile all custody records at one finalized SDK state via paginated storage reads."""
import argparse
import json
from collections import Counter, defaultdict
from itertools import chain

from sdk_wallet import supports_runtime, supports_sdk, iter_storage_pages, local, normalize_hash, require, rpc
from sdk_market_custody import paged_books


def issuance(height):
    require(height >= 0, "negative height")
    reward, total = 250_000_000, 0
    while height and reward:
        n = min(height, 42_000_000)
        total += n * reward
        height -= n
        reward //= 2
    return total


def storage_pages(endpoint, block, store, prefix):
    return iter_storage_pages(lambda method, *params: rpc(endpoint, method, list(params)),
                              block, store, prefix)


def rows(endpoint, block, decoder, store, prefix, version=10):
    mode = "decode-v38" if version >= 38 else "decode-v11" if version >= 11 else "decode"
    for pairs in storage_pages(endpoint, block, store, prefix):
        decoded = local(decoder, mode, store, data=pairs)
        require(len(decoded) == len(pairs), "incomplete SCALE decode")
        yield from decoded


def outstanding_exits(scan, networks):
    advances, positions, validators = Counter(), Counter(), Counter()
    queued = defaultdict(dict)
    for asset, index, height, vali, holder, count, amount, value in scan("SiltDelegation.Exits"):
        units = int(count)
        require(asset in networks and index not in queued[asset] and
                units > 0 and 0 <= amount <= value, "invalid early alpha withdrawal record")
        queued[asset][index] = height
        advances[asset] += amount
        positions[asset, vali, holder] += units
        validators[asset, vali] += units
    for asset, head, tail in scan("SiltDelegation.ExitBounds"):
        entries = queued.pop(asset, {})
        require(bool(entries) and tail - head == len(entries) and
                min(entries) == head and max(entries) == tail - 1,
                "incomplete early alpha withdrawal queue")
        heights = [entries[index] for index in sorted(entries)]
        require(heights == sorted(heights), "early alpha withdrawals are out of order")
    require(not queued, "missing early alpha withdrawal queue bounds")
    for store, expected in (("ExitShares", positions), ("ValidatorExitShares", validators),
                            ("ExitAdvances", advances)):
        recorded = {}
        for *parts, count in scan("SiltDelegation." + store):
            key = tuple(parts) if len(parts) > 1 else parts[0]
            require(key not in recorded and parts[0] in networks,
                    "invalid early alpha withdrawal aggregate")
            recorded[key] = int(count)
        require(all(recorded.get(key, 0) == expected[key] for key in set(expected) | set(recorded)),
                f"withdrawal records disagree with {store}")
    return positions, advances


def delegated_custody(scan, networks, version):
    exits, advances = outstanding_exits(scan, networks) if version >= 19 else ({}, {})
    shares, stakes = {}, Counter()
    for asset, validator, stake, count in scan("SiltDelegation.Pools"):
        count = int(count)
        key = (asset, validator)
        require(asset in networks and key not in shares and (stake == 0) == (count == 0),
                "invalid subnet validator stake record")
        stakes[asset] += stake
        shares[key] = count
    members = Counter()
    member_rows = scan("SiltDelegation.Members")
    if version >= 25:
        member_rows = chain(member_rows, scan("SiltDelegation.MemberSharesV2"))
    seen_positions = set()
    for asset, validator, holder, count in member_rows:
        position = (asset, validator, holder)
        require(position not in seen_positions, "duplicate subnet stake position")
        seen_positions.add(position)
        key = (asset, validator)
        require(key in shares, "subnet stake member refers to unknown validator")
        require(exits.pop((asset, validator, holder), 0) <= int(count),
                "withdrawal exceeds the holder's shares")
        members[key] += int(count)
    require(not exits, "withdrawal has no underlying holder shares")
    require(all(members[key] == count for key, count in shares.items()),
            "validator share total disagrees with holder positions")
    # Overdue rounds retain the historical pool stake used to calculate dividends.
    # Principal already paid to a holder has moved to ordinary alpha custody.
    for asset, amount in advances.items():
        require(amount <= stakes[asset], "withdrawal advance exceeds gross validator stake")
        stakes[asset] -= amount
    recorded = dict(scan("SiltDelegation.TotalStaked"))
    require(all(asset in networks and recorded.get(asset, 0) == stakes[asset]
                for asset in set(stakes) | set(recorded)), "subnet staking custody mismatch")
    return stakes


def reward_purchase_custody(scan, scalar, networks):
    total, funded = 0, {}
    for owner, asset, bps, price, cap, pending, carry, due in scan("SiltRewardBuy.Plans"):
        require(asset in networks and 1 <= bps <= 10000 and price > 0 and cap > 0 and
                0 <= pending <= cap and 0 <= carry < 10000 and (pending > 0) == (due is not None),
                "invalid reward purchase authorization or pending funds")
        if pending:
            funded[owner] = due
            total += pending
    require(total == scalar("SiltRewardBuy.Escrow"), "reward purchase escrow mismatch")
    links = {owner: (prev, nxt) for owner, prev, nxt in scan("SiltRewardBuy.Queue")}
    require(links.keys() == funded.keys(), "reward purchase queue differs from funded plans")
    current = scalar("SiltRewardBuy.Head", None)
    previous, prior_due, visited = None, 0, set()
    while current is not None:
        require(current in links and current not in visited and links[current][0] == previous
                and funded[current] >= prior_due, "invalid reward purchase execution queue")
        visited.add(current)
        prior_due = funded[current]
        previous, current = current, links[current][1]
    require(visited == links.keys() and scalar("SiltRewardBuy.Tail", None) == previous,
            "unreachable reward purchase queue entries")
    return total


def grant_custody(scan, version):
    grants = scan("SiltEconomy.Grants")
    if version < 38:
        return sum(grants) * 1_000_000
    reserves = {}
    for key, amount in scan("SiltEconomy.GrantReserves"):
        key = tuple(key)
        require(key not in reserves and amount > 0, "invalid fee grant reserve")
        reserves[key] = amount
    # Grants created before v38 carry their original implicit denomination.
    seen, total = set(), 0
    for key in grants:
        key = tuple(key)
        require(key not in seen, "duplicate fee grant")
        seen.add(key)
        total += reserves.pop(key, 1_000_000)
    require(not reserves, "fee reserve without a corresponding grant")
    return total


def reconcile(height, last_mined, scan, version=10):
    require(supports_sdk(version), "unsupported custody version")
    def scalar(store, default=0):
        result = list(scan(store))
        require(len(result) <= 1, f"duplicate scalar for {store}")
        return result[0] if result else default

    pow_issued, pos_issued = scalar("Silt.PowIssued"), scalar("Silt.PosIssued")
    require(pow_issued == issuance(last_mined) and pos_issued == issuance(height) - pow_issued,
            "phase issuance disagrees with canonical heights")
    liquid = sum(scan("Silt.Free"))
    def sum_positions(store):
        grains = count = 0
        for amount in scan(store):
            grains += amount
            count += int(amount > 0)
        return grains, count
    bonded, candidates = sum_positions("Silt.Bonds")
    nominated, nominators = sum_positions("Silt.Nominees")
    immature = sum(scan("Silt.Immature"))
    recomputed = [liquid, bonded, nominated, immature]
    totals = scalar("SiltTransactions.NativeTotals", [0]*4)
    if isinstance(totals, dict):
        require(totals["candidates"] == candidates and totals["nominators"] == nominators,
                "funded position count disagrees with underlying accounts")
        totals = totals["amounts"]
    require(totals == recomputed,
            "native bucket total disagrees with underlying accounts")
    unlocking = sum(sum(chunks) for chunks in scan("SiltStake.Unlocking"))
    require(unlocking == scalar("SiltStake.UnlockTotal"), "unbonding escrow mismatch")
    grants = grant_custody(scan, version)
    require(grants == scalar("SiltEconomy.GrantEscrow"), "fee grant escrow mismatch")
    buyers, reserved_refunds = Counter(), 0
    for asset, price, reserve in scan("SiltServices.Purchases"):
        buyers[asset] += price
        reserved_refunds += reserve
    service_silt = sum(scan("SiltServices.Offers")) + reserved_refunds
    require(service_silt == scalar("SiltServices.Sponsors"), "service fee reserve mismatch")

    networks, token_balances, asks = {}, Counter(), Counter()
    for asset, born, issued, lot, bounty, review in scan("SiltSubnets.Networks"):
        require(asset not in networks and 1 <= born <= height and lot > 0 and 1_000_000_000 % lot == 0,
                "invalid registered asset")
        require(issued <= issuance(height - born + 1), "subnet exceeds its age-based issuance ceiling")
        networks[asset] = dict(issued=issued, lot=lot, tasks=bounty + review)
    for asset, amount in scan("SiltSubnets.Holdings"):
        require(asset in networks, "holding refers to an unregistered asset")
        token_balances[asset] += amount
    book_silt = 0
    for row in (paged_books(scan) if version >= 22 else scan("SiltMarket.Books")):
        if version >= 11:
            asset, last_id, bid_rows, ask_rows = row
            sequence = set()
            for side, orders in ((-1, bid_rows), (1, ask_rows)):
                previous = None
                for _quantity, price, number in orders:
                    priority = (side * price, number)
                    require(price > 0 and 0 < number <= last_id and number not in sequence and
                            (previous is None or priority > previous), "invalid book order or priority")
                    sequence.add(number)
                    previous = priority
            require(not bid_rows or not ask_rows or bid_rows[0][1] <= ask_rows[0][1],
                    "crossed orderbook")
            bids = [(q, p) for q, p, _ in bid_rows]
            offers = [q for q, _, _ in ask_rows]
        else:
            asset, bids, offers = row
        require(asset in networks, "book refers to an unregistered asset")
        lot = networks[asset]["lot"]
        for quantity, price in bids:
            require(quantity > 0 and quantity % lot == 0 and price > 0, "invalid funded bid")
            book_silt += quantity // lot * price
        for quantity in offers:
            require(quantity > 0 and quantity % lot == 0, "invalid funded ask")
            asks[asset] += quantity
    require(book_silt == scalar("SiltMarket.NativeEscrow"), "bid collateral mismatch")
    held_for_services = dict(scan("SiltServices.Escrow"))
    require(all(a in networks and held_for_services.get(a, 0) == buyers[a]
                for a in set(held_for_services) | set(buyers)), "service token escrow mismatch")
    delegated = delegated_custody(scan, networks, version) if version >= 11 else Counter()
    subnet_burns = {}
    if version >= 15:
        for asset, amount in scan("SiltSubnets.Burned"):
            require(asset in networks and asset not in subnet_burns and 0 <= amount <= networks[asset]["issued"],
                    "invalid cumulative subnet burn")
            subnet_burns[asset] = amount
    for asset, n in networks.items():
        n.update(liquid=token_balances[asset], asks=asks[asset], services=buyers[asset])
        if version >= 11:
            n["staked"] = delegated[asset]
        existing_alpha = n["liquid"] + n["asks"] + n["services"] + n["tasks"] + delegated[asset]
        burned_alpha = subnet_burns.get(asset, 0)
        require(n["issued"] == existing_alpha + burned_alpha,
                f"{asset} balances and escrows disagree with its issuance after burns")
        if version >= 15:
            n.update(burned=burned_alpha, circulating=existing_alpha)

    burned = scalar("Silt.NativeBurned")
    categories = dict(liquid=liquid, bonded=bonded, nominated=nominated, immature=immature,
                      unbonding=unlocking, bids=book_silt, service_reserves=service_silt, fee_grants=grants)
    if version >= 11:
        categories["reward_purchases"] = reward_purchase_custody(scan, scalar, networks)
    existing = sum(categories.values())
    require(existing + burned == pow_issued + pos_issued, "SILT existence plus burns differs from gross issuance")
    return dict(height=height, last_mining_height=last_mined, pow_issued=pow_issued,
                pos_issued=pos_issued, burned=burned, existing=existing, custody=categories,
                funded_positions=dict(candidates=candidates, nominators=nominators), subnets=networks)


def finalized_ancestor(endpoint, requested_height):
    # Follow the actual finality head. An inconsistent best-chain index can
    # return a different block of exactly the requested height.
    block = normalize_hash(rpc(endpoint, "chain_getFinalizedHead", []))
    header = rpc(endpoint, "chain_getHeader", [block])
    require(header, "finalized header absent")
    tip = int(header["number"], 16)
    height = tip if requested_height is None else requested_height
    require(0 <= height <= tip, "requested height has not finalized")
    require(rpc(endpoint, "chain_getBlockHash", [tip]) == block,
            "finalized head disagrees with the canonical index")
    for parent_height in range(tip - 1, height - 1, -1):
        block = normalize_hash(header["parentHash"])
        header = rpc(endpoint, "chain_getHeader", [block])
        require(header and int(header["number"], 16) == parent_height, "missing finalized ancestry")
    require(rpc(endpoint, "chain_getBlockHash", [height]) == block,
            "requested block disagrees with finalized ancestry")
    return height, block, header


def audit(endpoint, decoder, requested_height):
    height, block, header = finalized_ancestor(endpoint, requested_height)
    version = rpc(endpoint, "state_getRuntimeVersion", [block])
    require(supports_runtime(version),
            "unsupported custody layout for this runtime version")
    spec = version["specVersion"]
    prefixes = local(decoder, "prefixes-v38" if spec >= 38 else "prefixes-v25" if spec >= 25 else "prefixes")
    counts = defaultdict(int)
    def scan(store):
        require(store in prefixes, f"custody decoder missing {store} for runtime {spec}")
        for row in rows(endpoint, block, decoder, store, prefixes[store], spec):
            counts[store] += 1
            yield row
    terminal = list(scan("Silt.TerminalPow"))
    last_mined = height
    if terminal:
        require(len(terminal) == 1, "ambiguous terminal mining block")
        last_mined = int(rpc(endpoint, "chain_getHeader", [terminal[0]])["number"], 16)
        require(last_mined < height and rpc(endpoint, "chain_getBlockHash", [last_mined]) == terminal[0],
                "terminal PoW hash is outside the requested canonical history")
    result = reconcile(height, last_mined, scan, spec)
    return dict(genesis=rpc(endpoint,"chain_getBlockHash",[0]), block=block, state_root=header["stateRoot"],
                storage_rows=dict(counts), **result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--height", type=int)
    parser.add_argument("--decoder", default="silt-custody")
    args = parser.parse_args()
    print(json.dumps(audit(args.rpc, args.decoder, args.height), indent=2))
