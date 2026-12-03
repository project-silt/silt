"""Verify ownership through a finalized live Silt v23→v24 code change and its first child."""
import argparse
import hashlib
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "clients"))
from sdk_custody import finalized_ancestor, issuance, reconcile, storage_pages
from sdk_signer_rewards_observer import commit_signers
from sdk_wallet import Chain, local, normalize_hash, require
from silt_cli_status import Scale
from silt_nominations import elected_exposures
from silt_rewards import RECENT_KEY, receipt_fees, staking_share

CODE = "0x3a636f6465"
VARIABLE = {"Silt.Free", "Silt.PosIssued", "SiltTransactions.NativeTotals"}
MARKET_MAPS = {"SiltMarket.Books", "SiltMarket.BookState", "SiltMarket.OrderPages", "SiltMarket.ById", "SiltMarket.ByOwner"}


def applied_record(data):
    return ({"height": data.number(4), "from": data.number(4), "to": data.number(4),
             "codeHash": data.take(32).hex()} if data.flag() else None)


def approval_state(chain, block):
    data = Scale(chain.call("state_call", "SiltUpgradeApi_status", "0x", block))
    version = data.number(4)
    plan = None
    if data.flag():
        plan = {"codeHash": data.take(32).hex(), "version": data.number(4), "earliest": data.number(4)}
    applied = applied_record(data)
    data.finish()
    return version, plan, applied


def submitted_code(wire):
    # Bare-v5 compact envelope, pallet and call, followed by the compact-length Wasm blob.
    max_wasm = 3 * 1024 * 1024
    tx = Scale(wire, byte_limit=max_wasm + 16)
    require(tx.length(max_wasm + 16) == len(tx.data) - tx.offset and bytes(tx.take(3)) == bytes([5, 2, 3]),
            "unexpected activation call")
    wasm = tx.take(tx.length(max_wasm))
    tx.finish()
    return wasm


def encoded_hash(rows):
    """Length-prefix keys and values, in storage-key order, including ownership keys."""
    digest = hashlib.sha256()
    for key, value in rows:
        for field in (key, value):
            raw = bytes.fromhex(field.removeprefix("0x"))
            digest.update(len(raw).to_bytes(4, "big"))
            digest.update(raw)
    return digest.hexdigest()


def storage_size(rows):
    # RPC hex includes a two-character 0x prefix. These are logical record sizes, before trie/database encoding.
    return {"records": len(rows), "keyBytes": sum((len(k) - 2) // 2 for k, _ in rows),
            "valueBytes": sum((len(v) - 2) // 2 for _, v in rows)}


def free_accounts(prefix, rows):
    accounts = {}
    for key, value in rows:
        suffix = bytes.fromhex(key[len(prefix):])
        amount = bytes.fromhex(value[2:])
        require(len(suffix) == 48 and len(amount) == 8 and
                suffix[:16] == hashlib.blake2b(suffix[16:], digest_size=16).digest(), "invalid native balance key")
        accounts[suffix[16:].hex()] = int.from_bytes(amount, "little")
    return accounts


def capture(chain, decoder, prefixes, height):
    height, block, header = finalized_ancestor(chain.endpoint, height)
    version = chain.call("state_getRuntimeVersion", block)
    require(version["specName"] == "silt-sdk", "unexpected chain runtime")
    member_stores = ["SiltDelegation.Members"]
    if version["specVersion"] >= 25:
        member_stores.append("SiltDelegation.MemberSharesV2")
    for name in member_stores:
        require(name in prefixes, f"custody decoder missing required position prefix {name}")
    stores, digests, sizes, free, market_storage = {}, {}, {}, {}, {}
    for store, prefix in sorted(prefixes.items()):
        raw, decoded = [], []
        for page in storage_pages(chain.endpoint, block, store, prefix):
            raw.extend(page)
            part = local(decoder, "decode-v11", store, data=page)
            require(len(part) == len(page), "incomplete custody decode")
            decoded.extend(part)
        stores[store] = decoded
        digests[store], sizes[store] = encoded_hash(raw), len(raw)
        if store in MARKET_MAPS:
            market_storage[store] = storage_size(raw)
        if store == "Silt.Free":
            free = free_accounts(prefix, raw)
    terminal = stores["Silt.TerminalPow"]
    require(len(terminal) == 1, "checkpoint must have completed the NPoS handoff")
    last_pow = int(chain.call("chain_getHeader", terminal[0])["number"], 16)
    require(chain.call("chain_getBlockHash", last_pow) == terminal[0] and last_pow < height, "invalid PoW history")
    custody = reconcile(height, last_pow, stores.__getitem__, version["specVersion"])
    independent_stake = sum(1 for name in member_stores for _, validator, holder, shares in stores[name]
                            if validator != holder and int(shares) > 0)
    counts = {}
    for asset in custody["subnets"]:
        sides = {}
        for side in ("Buy", "Sell"):
            page = chain.query({"BookPage": {"asset": list(asset.encode()), "side": side, "after": None, "limit": 1}}, block)
            sides[side] = page["total"]
            require(bool(page["total"]) == bool(page["orders"]), "inconsistent market view")
        counts[asset] = sides
    # Comparing the encoded order pages, order indexes and any legacy rows binds
    # every ID, owner, side, price and remaining amount without serializing the whole book in the receipt.
    wasm = bytes.fromhex(chain.call("state_getStorage", CODE, block)[2:])
    return dict(height=height, block=block, parent=header["parentHash"], stateRoot=header["stateRoot"],
                wasmSha256=hashlib.sha256(wasm).hexdigest(), version=version["specVersion"], digests=digests,
                sizes=sizes, free=free, custody=custody, independentAlphaPositions=independent_stake, orders=counts,
                elected=elected_exposures(chain, block), marketStorage=market_storage)


def check_reward_balances(before, after, expected):
    keys = set(before) | set(after) | set(expected)
    for owner in keys:
        require(after.get(owner, 0) - before.get(owner, 0) == expected.get(owner, 0),
                "spendable SILT changed outside the certified staking reward for " + owner)


def signed_rewards(chain, state, expected_fees=0):
    block, height = state["block"], state["height"]
    body = chain.call("chain_getBlock", block)["block"]
    require(body["header"]["parentHash"] == state["parent"] and int(body["header"]["number"], 16) == height,
            "RPC returned a different block body")
    _, signers = commit_signers(body["extrinsics"][0])
    grandparent = chain.call("chain_getHeader", state["parent"])["parentHash"]
    exposures = elected_exposures(chain, grandparent)
    active = {}
    for stash, allocations in exposures.items():
        position = chain.query({"Account": {"account": list(bytes.fromhex(stash))}}, grandparent)["stake"]
        signer = bytes(position["signing_key"]).hex()
        if signer in signers:
            active[signer] = allocations
    require(active.keys() == set(signers), "certificate includes an account outside its historical election")
    fees = receipt_fees(chain.call("state_getStorage", RECENT_KEY, block))
    require(fees == expected_fees, "observed transaction fees differ from the expected signed calls")
    payment = issuance(height) - issuance(height - 1) + fees
    recipients = set().union(*(set(owners) for owners in active.values()))
    credits = {owner: staking_share(owner, active, payment) for owner in recipients}
    require(sum(credits.values()) == payment, "staking shares do not sum to the exact block reward")
    return body, credits


def compare_pair(old, new, credits):
    require(new["parent"] == old["block"] and new["height"] == old["height"] + 1,
            "discontinuous upgrade checkpoints")
    for name, digest in old["digests"].items():
        if name not in VARIABLE:
            require(new["digests"][name] == digest, f"owned records changed in {name}")
    require(old["orders"] == new["orders"] and old["elected"] == new["elected"],
            "order totals or chain stake allocations changed")
    check_reward_balances(old["free"], new["free"], credits)
    earned = sum(credits.values())
    for field in ("existing", "pos_issued"):
        require(new["custody"][field] - old["custody"][field] == earned, "issuance or existence changed unexpectedly")
    require(new["custody"]["custody"]["liquid"] - old["custody"]["custody"]["liquid"] == earned,
            "native liquid supply delta differs from signed rewards")
    require(old["custody"]["subnets"] == new["custody"]["subnets"], "alpha supply, balances or stake changed")


def prove(chain, decoder, h, old_hash, new_hash, old_version, new_version):
    prefixes = local(decoder, "prefixes")
    require(old_hash != new_hash and new_version > old_version, "expected a distinct successor runtime")
    snapshots = [capture(chain, decoder, prefixes, n) for n in (h - 1, h, h + 1)]
    source, active, child = snapshots
    require([(s["version"], s["wasmSha256"]) for s in snapshots] ==
            [(old_version, old_hash), (new_version, new_hash), (new_version, new_hash)],
            "runtime version or on-chain :code hash differs from expected release at the boundary")
    require(any(o["Buy"] > 0 and o["Sell"] > 0 for o in source["orders"].values()), "expected a funded two-sided market")
    require(set(source["marketStorage"]) == MARKET_MAPS, "missing market storage measurements")
    require(source["independentAlphaPositions"] > 0 and source["custody"]["funded_positions"]["nominators"] > 0 and
            source["custody"]["funded_positions"]["candidates"] > 0 and
            any(net["staked"] > 0 for net in source["custody"]["subnets"].values()), "expected funded stake on both layers")
    source_version, approved, previous = approval_state(chain, source["block"])
    require(source_version == old_version and approved and approved["version"] == new_version and
            0 < approved["earliest"] <= h and previous is None, "missing eligible approval for the successor")
    enactment = {"height": h, "from": old_version, "to": new_version, "codeHash": approved["codeHash"]}
    credits_at = []
    for earlier, later in ((source, active), (active, child)):
        body, credits = signed_rewards(chain, later)
        if later is active:
            require(len(body["extrinsics"]) == 2, "expected only the stage and the authorized upgrade at activation")
            code = submitted_code(body["extrinsics"][1])
            require(hashlib.sha256(code).hexdigest() == new_hash, "submitted code differs from the adopted release")
            require(hashlib.blake2b(code, digest_size=32).hexdigest() == approved["codeHash"],
                    "submitted code differs from the approved commitment")
        else:
            require(len(body["extrinsics"]) == 1, "expected only NPoS block opening in the successor execution test")
        require(approval_state(chain, later["block"]) == (new_version, None, enactment),
                "successor state did not consume and retain the exact enacted approval")
        live = Scale(chain.call("state_call", "SiltUpgradeAuditApi_active_receipt", "0x", later["block"]))
        require(applied_record(live) == (None if later is active else enactment),
                "successor first-execution receipt at the wrong height")
        live.finish()
        compare_pair(earlier, later, credits)
        credits_at.append({"height": later["height"], "recipients": credits, "total": sum(credits.values())})
    return {"genesis": chain.genesis, "activationHeight": h, "approval": approved, "enactment": enactment,
            "checkpoints": [{k: s[k] for k in ("height", "block", "parent", "stateRoot", "wasmSha256", "version", "custody")}
                            for s in snapshots], "reconciledRewardsGrains": credits_at,
            "marketOrderCounts": source["orders"], "independentAlphaPositions": source["independentAlphaPositions"],
            "marketStorage": source["marketStorage"],
            "marketKeyValueBytes": sum(row["keyBytes"] + row["valueBytes"] for row in source["marketStorage"].values()),
            "nativeFreeAccountsCompared": len(set().union(*(s["free"] for s in snapshots))),
            "unchangedStores": {name: {"records": source["sizes"][name], "sha256": digest}
                                for name, digest in source["digests"].items() if name not in VARIABLE},
            "checks": "Three adjacent finalized states. All open orders, their owners and indexes, individual alpha balances, staking shares, bonds, nominations and escrow rows compared by full storage keys and values. Each free SILT account reconciled against the independently calculated subsidy share from parent-signing stake."}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--rpc", required=True)
    p.add_argument("--genesis", required=True)
    p.add_argument("--wallet", default="silt-wallet")
    p.add_argument("--decoder", default="silt-custody")
    p.add_argument("--height", required=True, type=int)
    p.add_argument("--old-wasm-sha256", required=True)
    p.add_argument("--new-wasm-sha256", required=True)
    p.add_argument("--old-version", type=int, default=23)
    p.add_argument("--new-version", type=int, default=24)
    p.add_argument("--output", required=True, type=Path)
    args = p.parse_args()
    chain = Chain(args.wallet, args.rpc, normalize_hash(args.genesis))
    evidence = prove(chain, args.decoder, args.height, args.old_wasm_sha256, args.new_wasm_sha256,
                     args.old_version, args.new_version)
    with args.output.open("x") as out:
        json.dump(evidence, out, indent=2, sort_keys=True, allow_nan=False)
        out.write("\n")
