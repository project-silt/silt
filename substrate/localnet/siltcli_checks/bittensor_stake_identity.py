"""Rehearse stake exits, transaction costs, hotkey rotation and UID recycling on pinned Subtensor."""
import argparse
import json
from decimal import Decimal
from hashlib import blake2b
from pathlib import Path
import secrets
import tempfile
import time

from bittensor._transport.codec import RuntimeCodec

from bittensor_delegated_payout import CODE, SPEC, Reference
from bittensor_payout import position
from bittensor_reference import IMAGE, official_node, wait_until


def exercise(port, home, btcli):
    ref = Reference(port, home, btcli)
    ref.n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))["data"]["netuid"]
    n = ref.n
    base = ("--netuid", n)
    hot = {label: ref.hot(who) for label, who in (("owner", "owner"), ("old", "miner"),
                                                  ("rotated", "second"), ("incoming", "validator"))}
    backer = ref.keys["first"][0].ss58_address
    cold = {who: ref.keys[who][0].ss58_address for who in ("owner", "first", "miner", "validator", "second")}

    def system(who, height):
        account = ref.st.query(("System", "Account"), [who], block=height)
        return dict(free=account["data"]["free"], nonce=account["nonce"])

    def snapshot(height, signer):
        block = ref.rpc("chain_getBlockHash", height)
        count = ref.read("SubnetworkN", n, at=height)
        return dict(height=height, block=block, signer=system(signer, height), population=count,
                    capacity=ref.read("MaxAllowedUids", n, at=height),
                    occupant=ref.read("Keys", n, 1, at=height) if count > 1 else None,
                    uids={k: ref.read("Uids", n, v, at=height) for k, v in hot.items()},
                    backingAlpha={k: position(ref.rpc, n, hot[k], backer, block)
                                  for k in ("old", "rotated", "incoming")})

    def measured(label, signer, words, execute):
        def stale(tx):
            err = tx.get("error")
            return not tx.get("block_hash") and isinstance(err, dict) and err.get("name") in ("BadProof", "AncientBirthBlock")

        prior = ref.report["operations"].get(label)
        if prior and stale(prior["result"]) and prior["nonceDelta"] == 0:
            ref.report.setdefault("developmentEraRefusals", []).append(prior)
            del ref.report["operations"][label]
        def perform():
            # Preserve an inclusion even if collecting its later state or events is interrupted.
            pending = home / (label + ".receipt.json")
            if pending.exists():
                record = json.loads(pending.read_text())
                assert record["genesis"] == ref.genesis and record["command"] == words and record["signer"] == signer
                start, tx = record["start"], record["tx"]
            else:
                start = ref.height()
                for attempt in range(8):
                    tx = execute()
                    if not stale(tx):
                        break
                    ref.report.setdefault("developmentEraRefusals", []).append(dict(label=label, result=tx))
                    time.sleep(.5)
                else:
                    raise RuntimeError((label, "development block era repeatedly rejected", tx))
                staged = pending.with_suffix(".new")
                staged.write_text(json.dumps(dict(genesis=ref.genesis, start=start, tx=tx, command=words, signer=signer)))
                staged.replace(pending)
            if not tx.get("block_hash"):
                end = wait_until(ref.height, lambda h: h >= start + 3, "observation after client or pool refusal")
                before, after = snapshot(start, signer), snapshot(end, signer)
                assert before["signer"] == after["signer"] and before["uids"] == after["uids"], tx
                return dict(command=words, signer=signer, outcome="no inclusion observed", result=tx,
                            before=before, after=after, freeDelta=0, nonceDelta=0, feeRao=0)
            height = ref.on_chain(tx)
            before, after = snapshot(height - 1, signer), snapshot(height, signer)
            idx = int(tx["extrinsic_id"].split("-")[1])
            events = [dict(module=e["module_id"], name=e["event_id"], fields=e["attributes"])
                      for e in ref.st.query(("System","Events"), block=height) if e["extrinsic_idx"] == idx]
            fees = [e["fields"]["actual_fee"] for e in events if e["name"] == "TransactionFeePaid"]
            fee = int(Decimal(str(tx.get("fee_tao") or 0)) * 10**9)
            assert sum(fees) == fee, (tx, fees, events)
            assert after["signer"]["nonce"] == before["signer"]["nonce"] + 1
            outcome = "included success" if tx["success"] else "included dispatch failure"
            assert any(e["name"] == ("ExtrinsicSuccess" if tx["success"] else "ExtrinsicFailed") for e in events), tx
            return dict(command=words, signer=signer, outcome=outcome, result=tx, events=events,
                        before=before, after=after, feeRao=fee,
                        freeDelta=after["signer"]["free"] - before["signer"]["free"], nonceDelta=1)
        return ref.once(label, perform)

    def normal(label, who, *args):
        return measured(label, cold[who], list(args), lambda: ref.command(who, *args, ok=None))

    def raw(label, who, name, args, *, hotkey=False):
        words = ["call", name, "--args", json.dumps(args), "--signer", "hotkey" if hotkey else "coldkey",
                 "--no-mev-shield"]
        return measured(label, ref.hot(who) if hotkey else cold[who], words,
                        lambda: ref.command(who, *words, ok=None))

    def fund(label, address, amount):
        return ref.once(label, lambda: ref.command("owner", "wallet", "transfer", "--dest", address,
                                                  "--amount", amount))

    def ok(row):
        assert row["outcome"] == "included success", row

    def denied(row):
        assert row["outcome"] != "included success", row
        if row["nonceDelta"]:
            assert row["freeDelta"] == -row["feeRao"], row
        assert row["before"]["uids"] == row["after"]["uids"]

    ref.config("adminWindow", "sudo_set_admin_freeze_window", window=0)
    for label, method, params in (
            ("minSeats", "sudo_set_min_allowed_uids", dict(netuid=n, min_allowed_uids=0)),
            ("permitCap", "sudo_set_max_allowed_validators", dict(netuid=n, max_allowed_validators=1)),
            ("twoSeats", "sudo_set_max_allowed_uids", dict(netuid=n, max_allowed_uids=2)),
            ("minFree", "sudo_set_min_non_immune_uids", dict(netuid=n, min=0)),
            ("noImmunity", "sudo_set_immunity_period", dict(netuid=n, immunity_period=0))):
        ref.config(label, method, **params)

    fund("registrationFunds", cold["miner"], "100")
    fund("incomingFunds", cold["validator"], "100")
    fund("backerFunds", backer, "3")
    for label in ("old","rotated","incoming"):
        fund("workKeyFee-" + label, hot[label], "0.03")
    def register(who):
        def enroll():
            start = ref.height()
            assert ref.read("Uids", n, ref.hot(who), at=start) is None
            first = snapshot(start, cold[who])
            result = ref.ensure_uid(who, 1)
            hi = result["confirmedAt"]
            # UID confirmation polls finalized heights. Search back from that poll so
            # a delayed shield reveal does not require archive state at submission.
            lo = hi - 1
            step = 1
            while lo > start and ref.read("Uids", n, ref.hot(who), at=lo) is not None:
                step *= 2
                lo = max(start, hi - step)
            while hi - lo > 1:
                mid = (hi + lo) // 2
                if ref.read("Uids", n, ref.hot(who), at=mid) is None:
                    lo = mid
                else:
                    hi = mid
            before, after = snapshot(hi-1, cold[who]), snapshot(hi, cold[who])
            return dict(command=["subnet","register","--netuid",n],outcome="finalized shielded registration",
                        signer=cold[who],result=result,before=before,after=after,beforeSubmission=first,
                        totalFreeDelta=after["signer"]["free"]-first["signer"]["free"],
                        totalNonceDelta=after["signer"]["nonce"]-first["signer"]["nonce"])
        return ref.once("enroll-" + who, enroll)
    register("miner")
    ref.once("activate", lambda: ref.net("owner", "sudo", "start"))

    def trade(label, side, amount):
        return normal(label, "first", "stake", side, *base, "--hotkey", hot["old"],
                      "--amount-tao" if side == "add" else "--amount-alpha", amount, "--no-mev-shield")
    denied(trade("noPositionExit", "remove", "0.05"))
    denied(trade("overBalanceBuy", "add", "20"))
    denied(raw("rawOverBalanceBuy", "first", "SubtensorModule.add_stake",
               dict(netuid=n, hotkey=hot["old"], amount_staked=20_000_000_000)))
    denied(raw("rawNoPositionExit", "first", "SubtensorModule.remove_stake",
               dict(netuid=n, hotkey=hot["old"], amount_unstaked=50_000_000)))
    buy = trade("fundedBuy", "add", "0.3")
    ok(buy)
    assert buy["after"]["backingAlpha"]["old"] > buy["before"]["backingAlpha"]["old"]
    assert buy["freeDelta"] == -300_000_000 - buy["feeRao"]
    sale = trade("partialExit", "remove", "0.02")
    ok(sale)
    assert sale["after"]["backingAlpha"]["old"] < sale["before"]["backingAlpha"]["old"] and sale["freeDelta"] > 0
    oversized = trade("overPositionExit", "remove", "1000")
    denied(oversized)
    assert oversized["result"]["error"]["name"] == "NotEnoughStakeToWithdraw"
    ok(trade("topUpBeforeRawOversizedExit", "add", "0.2"))
    raw_oversized = raw("rawOverPositionExit", "first", "SubtensorModule.remove_stake",
                        dict(netuid=n, hotkey=hot["old"], amount_unstaked=1_000_000_000_000))
    ok(raw_oversized)
    assert raw_oversized["before"]["backingAlpha"]["old"] > 0
    assert raw_oversized["after"]["backingAlpha"]["old"] == 0 and raw_oversized["freeDelta"] > 0
    ok(trade("backBeforeRotation", "add", "0.1"))

    # The CLI's ordinary full hotkey swap preserves a backer's position.
    args = dict(hotkey=hot["old"],new_hotkey=hot["rotated"],netuid=None)
    denied(raw("foreignRotation", "validator", "SubtensorModule.swap_hotkey", args))
    rotation = normal("rotate", "miner", "wallet", "swap-hotkey", "--new-hotkey", hot["rotated"])
    ok(rotation)
    assert rotation["before"]["occupant"] == hot["old"] and rotation["after"]["occupant"] == hot["rotated"]
    assert rotation["before"]["uids"]["old"] == rotation["after"]["uids"]["rotated"] == 1
    assert rotation["after"]["uids"]["old"] is None and rotation["after"]["backingAlpha"]["old"] == 0
    def rotation_pool():
        return {direction:{role:{field:ref.read(field, *params, at=rotation[direction]["height"])
                                 for field, params in (("AlphaV2", (hot[role], backer, n)),
                                                       ("TotalHotkeyAlpha", (hot[role], n)),
                                                       ("TotalHotkeySharesV2", (hot[role], n)))}
                           for role in ("old","rotated")} for direction in ("before","after")}
    pools = ref.once("rotationStakePools", rotation_pool)
    pool_delta = pools["after"]["rotated"]["TotalHotkeyAlpha"] - pools["before"]["old"]["TotalHotkeyAlpha"]
    assert pools["after"]["old"]["TotalHotkeyAlpha"] == pools["before"]["rotated"]["TotalHotkeyAlpha"] == 0
    before_position = rotation["before"]["backingAlpha"]["old"]
    after_position = rotation["after"]["backingAlpha"]["rotated"]
    assert before_position > 0 and -1 <= after_position-before_position <= pool_delta+1
    serve = dict(netuid=n, version=1, ip=3221225985, port=8123, ip_type=4, protocol=4, placeholder1=0, placeholder2=0)
    denied(raw("oldWorkKeyRefused", "miner", "SubtensorModule.serve_axon", serve, hotkey=True))
    ok(raw("newWorkKeyAccepted", "second", "SubtensorModule.serve_axon", serve, hotkey=True))

    replacement = register("validator")
    assert replacement["before"]["uids"]["rotated"] == replacement["after"]["uids"]["incoming"] == 1
    assert replacement["after"]["uids"]["rotated"] is None and replacement["after"]["occupant"] == hot["incoming"]
    assert replacement["after"]["population"] == replacement["after"]["capacity"] == 2
    assert replacement["after"]["backingAlpha"]["incoming"] == 0
    assert replacement["after"]["backingAlpha"]["rotated"] == replacement["before"]["backingAlpha"]["rotated"] > 0
    denied(raw("evictedKeyRefused", "second", "SubtensorModule.serve_axon", serve, hotkey=True))
    ok(raw("successorKeyAccepted", "validator", "SubtensorModule.serve_axon", serve, hotkey=True))
    exit_old = normal("withdrawAfterUidReuse", "first", "stake", "remove", *base, "--hotkey", hot["rotated"],
                      "--amount-alpha", "all", "--no-mev-shield")
    ok(exit_old)
    assert exit_old["after"]["backingAlpha"]["rotated"] == 0 and exit_old["freeDelta"] > 0
    limit = raw("unfillableBuyLimit", "first", "SubtensorModule.add_stake_limit",
                dict(netuid=n, hotkey=hot["incoming"], amount_staked=50_000_000, limit_price=1,
                     allow_partial=False))
    denied(limit)
    assert limit["result"]["error"]["name"] == "PriceLimitExceeded"
    assert limit["before"]["backingAlpha"]["incoming"] == limit["after"]["backingAlpha"]["incoming"] == 0
    def authority_surface():
        head = ref.rpc("chain_getFinalizedHead")
        version = ref.rpc("state_getRuntimeVersion", head)
        encoded = bytes.fromhex(ref.rpc("state_getMetadata", head).removeprefix("0x"))
        codec = RuntimeCodec(encoded, spec_version=version["specVersion"],
                             transaction_version=version["transactionVersion"])
        pallets = {p.name: p for p in codec.metadata_ir().pallets}
        keywords = ("claim", "unbond", "nominat", "withdraw")
        return dict(finalizedBlock=head, metadataVersion=encoded[4],
                    metadataBlake2b256=blake2b(encoded, digest_size=32).hexdigest(),
                    pallets=list(pallets), subtensorCallsMatching=list(keywords),
                    relatedSubtensorCalls=[c.name for c in pallets["SubtensorModule"].calls
                                           if any(word in c.name for word in keywords)])

    surface = ref.once("authorityRuntimeMetadata", authority_surface)
    assert {"Aura", "Grandpa"} <= set(surface["pallets"])
    assert {"Staking", "NPoS", "NominationPools"}.isdisjoint(surface["pallets"])
    return {**ref.report,"scope":"Official local Subtensor. Direct upstream staking and rotation calls, shielded enrollment with finalized UID readback.",
            "image":IMAGE,"referenceSpec":SPEC,"runtimeCodeHash":CODE,"units":"TAO and subnet alpha in 10^-9 units",
            "testParameters":{"ordinarySeats":1,"ownerUid":0,"capacity":2,"minNonImmuneUids":0,"immunityPeriod":0},
            "measuredHotkeys":hot,"externalBacker":backer}


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--port", type=int, help="resume an existing pinned reference on loopback")
    p.add_argument("--home", type=Path, help="private checkpoint directory for an existing rehearsal")
    args = p.parse_args()
    if args.port:
        if not args.home: p.error("--home is required with --port")
        args.home.mkdir(parents=True,exist_ok=True,mode=0o700)
        result=exercise(args.port,args.home,args.btcli)
    else:
        with tempfile.TemporaryDirectory(prefix="silt-bt-stake-identity-") as home, official_node("silt-bt-stake-"+secrets.token_hex(5)) as port:
            result=exercise(port,Path(home),args.btcli)
    args.output.write_text(json.dumps(result, indent=2)+"\n")
