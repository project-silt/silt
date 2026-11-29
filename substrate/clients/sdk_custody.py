"""Reconcile all custody records at one finalized SDK state via paginated storage reads."""
import argparse
import json
from collections import Counter, defaultdict

from sdk_wallet import local, normalize_hash, require, rpc


def issuance(height):
    require(height >= 0, "negative height")
    reward, total = 250_000_000, 0
    while height and reward:
        n = min(height, 42_000_000)
        total += n * reward
        height -= n
        reward //= 2
    return total


def rows(endpoint, block, decoder, store, prefix):
    after = None
    while True:
        keys = rpc(endpoint, "state_getKeysPaged", [prefix, 64, after, block])
        require(len(keys) <= 64 and keys == sorted(set(keys)) and
                all(k.startswith(prefix) and (after is None or k > after) for k in keys),
                f"invalid storage page for {store}")
        if not keys:
            return
        changes = rpc(endpoint, "state_queryStorageAt", [keys, block])
        require(len(changes) == 1 and changes[0]["block"] == block, "storage block changed")
        pairs = changes[0]["changes"]
        require(sorted(k for k, v in pairs if v is not None) == keys and len(pairs) == len(keys),
                f"incomplete storage values for {store}")
        decoded = local(decoder, "decode", store, data=pairs)
        require(len(decoded) == len(keys), "incomplete SCALE decode")
        yield from decoded
        after = keys[-1]
        if len(keys) < 64:
            return


def reconcile(height, last_mined, scan):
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
    grants = sum(scan("SiltEconomy.Grants")) * 1_000_000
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
    for asset, bids, offers in scan("SiltMarket.Books"):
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
    for asset, n in networks.items():
        n.update(liquid=token_balances[asset], asks=asks[asset], services=buyers[asset])
        require(n["issued"] == n["liquid"] + n["asks"] + n["services"] + n["tasks"],
                f"{asset} balances and escrows disagree with its issuance")

    burned = scalar("Silt.NativeBurned")
    categories = dict(liquid=liquid, bonded=bonded, nominated=nominated, immature=immature,
                      unbonding=unlocking, bids=book_silt, service_reserves=service_silt, fee_grants=grants)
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
    require(version["specName"] == "silt-sdk" and version["specVersion"] == 10,
            "unsupported custody layout for this runtime version")
    prefixes = local(decoder, "prefixes")
    counts = defaultdict(int)
    def scan(store):
        for row in rows(endpoint, block, decoder, store, prefixes[store]):
            counts[store] += 1
            yield row
    terminal = list(scan("Silt.TerminalPow"))
    last_mined = height
    if terminal:
        require(len(terminal) == 1, "ambiguous terminal mining block")
        last_mined = int(rpc(endpoint, "chain_getHeader", [terminal[0]])["number"], 16)
        require(last_mined < height and rpc(endpoint, "chain_getBlockHash", [last_mined]) == terminal[0],
                "terminal PoW hash is outside the requested canonical history")
    result = reconcile(height, last_mined, scan)
    return dict(genesis=rpc(endpoint,"chain_getBlockHash",[0]), block=block, state_root=header["stateRoot"],
                storage_rows=dict(counts), **result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", required=True)
    parser.add_argument("--height", type=int)
    parser.add_argument("--decoder", default="silt-custody")
    args = parser.parse_args()
    print(json.dumps(audit(args.rpc, args.decoder, args.height), indent=2))
