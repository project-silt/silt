"""Exercise spec-499 batch and custody decisions with stock btcli on disposable loopback RPC."""

import argparse
import hashlib
import json
from pathlib import Path
import secrets
import tempfile

from bittensor._transport.errors import ExtrinsicSubmissionRejected

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import signed_events, submit
from bittensor_payout import account
from bittensor_reference import official_node, wait_until
from bittensor_v42_commands import dispatch_path


def receipt(ref, tx):
    if not tx.get("extrinsic_id"):
        raise ValueError(f"Upstream client or transaction pool declined inclusion: {tx}")
    height, events, fee = signed_events(ref, tx)
    return dict(
        height=height,
        hash=tx["block_hash"],
        index=tx["extrinsic_id"],
        success=tx["success"],
        dispatch=dispatch_path(ref, tx),
        feeRao=fee,
        events=events,
    )


def observe(ref, tx, prior, signer, method):
    if tx.get("extrinsic_id"):
        return receipt(ref, tx)
    assert not tx.get("success") and tx.get("error"), tx
    end = int(ref.rpc("chain_getHeader")["number"], 16) + 1
    wait_until(ref.height, lambda h: h >= end, "finalized failure observation")

    def nonce(h):
        return ref.st.query(("System", "Account"), [signer], block=h)["nonce"]

    if nonce(prior) == nonce(end):
        return dict(
            height=end,
            hash=ref.rpc("chain_getBlockHash", end),
            success=False,
            observation="stock client refusal without nonce consumption",
            directError=tx["error"]["name"],
            feeRao=0,
            events=[],
        )
    for h in range(prior + 1, end + 1):
        if nonce(h) == nonce(prior):
            continue
        block_hash = ref.rpc("chain_getBlockHash", h)
        block = ref.st._call(ref.st._client._substrate.get_block(block_hash=block_hash))
        for i, xt in enumerate(block["extrinsics"]):
            call = xt["call"]
            if xt.get("address") != signer or call["call_module"] + "." + call["call_function"] != method:
                continue
            events = [e for e in ref.st.query(("System", "Events"), block=h) if e["extrinsic_idx"] == i]
            assert any(e["event_id"] == "ExtrinsicFailed" for e in events), events
            return dict(
                height=h,
                hash=block_hash,
                index=f"{h}-{i:04}",
                success=False,
                directError=tx["error"]["name"],
                dispatch=[{"call": method, "index": call["call_index"]}],
                observation="finalized dispatch failure",
                feeRao=sum(
                    e["attributes"]["actual_fee"] for e in events if e["event_id"] == "TransactionFeePaid"
                ),
                events=[dict(name=e["event_id"], fields=e["attributes"]) for e in events],
            )
    raise AssertionError((signer, method, prior, end, "nonce changed without matching extrinsic"))


def setup(ref):
    n = ref.once("create", lambda: ref.command("owner", "subnet", "create"))["data"]["netuid"]
    ref.n = n
    for name, method, fields in [
        ("freeze", "admin_freeze_window", dict(window=0)),
        ("rate", "weights_set_rate_limit", dict(netuid=n, weights_set_rate_limit=0)),
        ("public", "commit_reveal_weights_enabled", dict(netuid=n, enabled=False)),
        ("tempo", "tempo", dict(netuid=n, tempo=34)),
        ("period", "commit_reveal_weights_interval", dict(netuid=n, interval=1)),
    ]:
        ref.on_chain(ref.config(name, "sudo_set_" + method, **fields))
    ref.on_chain(
        ref.once(
            "hot-funds",
            lambda: ref.command("owner", "wallet", "transfer", "--dest", ref.hot("owner"), "--amount", "20"),
        )
    )
    ref.on_chain(ref.once("start", lambda: ref.net("owner", "sudo", "start")))
    return n


def run(ref, section, output):
    n = setup(ref)
    result = {k: ref.report[k] for k in ("spec", "cli", "runtimeCodeHash", "genesis", "image")}
    result.update(netuid=n, section=section, cases={})

    def record(label, row):
        result["cases"][label] = row
        output.write_text(json.dumps(result, indent=2) + "\n")
        print(label, flush=True)

    if section == "setup":
        record("setup", dict(netuid=n))
    elif section == "grading":
        grading(ref, record)
    elif section == "settings":
        settings(ref, record)
    else:
        handoff(ref, record)


def grading(ref, record):
    n, hot = ref.n, ref.hot("owner")

    def snapshot(h):
        return dict(
            weights=ref.read("Weights", n, 0, at=h), commits=ref.read("WeightCommits", n, hot, at=h) or []
        )

    def finalized_negative(label, method, params, error):
        key = ref.keys["owner"][1]

        def nonce(h):
            return ref.st.query(("System", "Account"), [hot], block=h)["nonce"]

        start = ref.height()
        current = nonce(start)

        async def sign_and_submit():
            connection = ref.st._client._substrate.raw
            call = await connection.compose_call("SubtensorModule", method, params)
            signed = await connection.create_signed_extrinsic(call, key, nonce=current)
            return await connection.submit_extrinsic(signed, wait_for_finalization=True)

        try:
            outcome = ref.st._call(sign_and_submit())
        except ExtrinsicSubmissionRejected as err:
            code = {"InputLengthsUnequal": 18, "NoWeightsCommitFound": 16}[error]
            assert str(err) == f"Invalid Transaction: Custom error: {code}", err
            end = wait_until(ref.height, lambda h: h >= start + 2, "finalized pool-refusal observation")
            row = dict(
                observation="signed SDK transaction rejected by node admission",
                directError=error,
                poolError=str(err),
                height=end,
                hash=ref.rpc("chain_getBlockHash", end),
                feeRao=0,
                nonceDelta=nonce(end) - current,
                before=snapshot(start),
                after=snapshot(end),
            )
            assert row["nonceDelta"] == 0 and row["before"] == row["after"]
            record(label + "-runtime", row)
            return
        h = outcome.block_number
        assert (
            outcome.finalized
            and outcome.is_success is False
            and ref.rpc("chain_getBlockHash", h) == outcome.block_hash
        ), outcome
        assert outcome.error_message["name"] == error and nonce(h) - nonce(h - 1) == 1, outcome
        events = [
            dict(name=e["event_id"], fields=e["attributes"])
            for e in ref.st.query(("System", "Events"), block=h)
            if e["extrinsic_idx"] == outcome.extrinsic_idx
        ]
        assert any(e["name"] == "ExtrinsicFailed" for e in events)
        assert not any(e["name"] in ("WeightsSet", "WeightsBatchRevealed") for e in events)
        row = dict(
            height=h,
            hash=outcome.block_hash,
            index=f"{h}-{outcome.extrinsic_idx:04}",
            extrinsicHash=outcome.extrinsic_hash,
            directError=error,
            observation="signed SDK runtime control",
            feeRao=outcome.total_fee_amount,
            nonceDelta=1,
            before=snapshot(h - 1),
            after=snapshot(h),
            events=events,
        )
        assert row["before"] == row["after"]
        record(label + "-runtime", row)

    def apply(label, method, params, success):
        prior = int(ref.rpc("chain_getHeader")["number"], 16)
        direct = submit(ref, "owner", "SubtensorModule." + method, params, hot=True)
        evidence = observe(ref, direct, prior, hot, "SubtensorModule." + method)
        h = evidence["height"]
        before, after = snapshot(h - 1 if evidence.get("index") else prior), snapshot(h)
        evidence.update(before=before, after=after)
        record(label, evidence)
        assert direct["success"] == success, (label, direct)
        if not success and not evidence.get("index"):
            finalized_negative(label, method, params, evidence["directError"])
        return evidence

    ref.on_chain(
        ref.raw(
            "owner",
            "AdminUtils.sudo_set_commit_reveal_weights_enabled",
            dict(netuid=n, enabled=False),
            sudo=True,
            hot=False,
        )
    )
    bad = 65534
    r = apply(
        "set-mixed",
        "batch_set_weights",
        dict(netuids=[n, bad, n], weights=[[[0, 11]], [[0, 22]], [[0, 33]]], version_keys=[0, 0, 0]),
        True,
    )

    def item_errors(row):
        return [e for e in row["events"] if e["name"] == "BatchWeightItemFailed"]

    assert len(item_errors(r)) == 1 and r["after"]["weights"] == [(0, 65535)], r
    assert sum(e["name"] == "WeightsSet" for e in r["events"]) == 2
    r = apply(
        "set-length-mismatch",
        "batch_set_weights",
        dict(netuids=[n, n], weights=[[[0, 11]]], version_keys=[0, 0]),
        False,
    )
    assert r["before"] == r["after"]
    ref.on_chain(
        ref.raw(
            "owner",
            "AdminUtils.sudo_set_commit_reveal_weights_enabled",
            dict(netuid=n, enabled=True),
            sudo=True,
            hot=False,
        )
    )
    salts = [[101, 104], [202, 205]]

    def vec(values):
        return bytes([len(values) << 2]) + b"".join(v.to_bytes(2, "little") for v in values)

    def digest(salt):
        payload = account(hot) + n.to_bytes(2, "little") + vec([0]) + vec([65535]) + vec(salt) + bytes(8)
        return "0x" + hashlib.blake2b(payload, digest_size=32).hexdigest()

    hashes = list(map(digest, salts))
    r = apply(
        "commit-mixed",
        "batch_commit_weights",
        dict(netuids=[n, bad, n], commit_hashes=[hashes[0], hashes[0], hashes[1]]),
        True,
    )
    assert len(item_errors(r)) == 1 and [item[0] for item in r["after"]["commits"]][-2:] == hashes, r
    target = r["after"]["commits"][-1][1] + ref.read("RevealPeriodEpochs", n)
    wait_until(
        lambda: ref.read("SubnetEpochIndex", n),
        lambda epoch: epoch >= target,
        "manual batch reveal window",
        240,
    )

    def reveal(label, salts, ok):
        return apply(
            label,
            "batch_reveal_weights",
            dict(
                netuid=n,
                uids_list=[[0], [0]],
                values_list=[[65535], [65535]],
                salts_list=salts,
                version_keys=[0, 0],
            ),
            ok,
        )

    failed = reveal("reveal-bad-second", [salts[0], [999]], False)
    assert (
        failed["before"] == failed["after"]
        and [item[0] for item in failed["after"]["commits"]][-2:] == hashes
    )
    assert not any(e["name"] == "WeightsSet" for e in failed["events"])
    done = reveal("reveal-corrected", salts, True)
    assert not done["after"]["commits"] and any(e["name"] == "WeightsBatchRevealed" for e in done["events"])


def compare_step(ref, record, label, who, words, method, snapshot, success=True):
    signer = ref.keys[who][0].ss58_address

    def execute():
        prior = int(ref.rpc("chain_getHeader")["number"], 16)
        for _ in range(6):
            tx = ref.command(who, *words, ok=None)
            error = tx.get("error") or {}
            if (
                tx.get("block_hash")
                or not isinstance(error, dict)
                or error.get("name") not in ("BadProof", "AncientBirthBlock")
            ):
                break
        assert tx.get("success") == success, (label, tx)
        ev = observe(ref, tx, prior, signer, method)
        if not success and isinstance(tx.get("error"), dict):
            ev["directError"] = tx["error"]["name"]
        if "--sudo" in words and success:
            assert any(e["name"] == "Sudid" and "Ok" in str(e["fields"]) for e in ev["events"]), ev
        assert not success or any(d["call"] == method for d in ev["dispatch"]), ev
        prev = ev["height"] - 1 if ev.get("index") else prior
        ev.update(command=words, signer=signer, before=snapshot(prev), after=snapshot(ev["height"]))
        return ev

    step = ref.once("partial-" + label, execute)
    record(label, step)
    return step


def settings(ref, record):
    for name, method, field, value, root in [
        ("kappa", "kappa", "Kappa", 32001, True),
        ("activity_cutoff", "activity_cutoff", "ActivityCutoff", 350, False),
        ("bonds_moving_avg", "bonds_moving_average", "BondsMovingAverage", 810000, False),
        ("bonds_penalty", "bonds_penalty", "BondsPenalty", 63000, False),
    ]:
        call = "AdminUtils.sudo_set_" + method
        if name == "activity_cutoff":
            minimum = ref.read("MinActivityCutoff")
            if value < minimum:
                rejected = [
                    "call",
                    call,
                    "--args",
                    json.dumps(dict(netuid=ref.n, activity_cutoff=value)),
                    "--signer",
                    "coldkey",
                    "--no-mev-shield",
                ]
                tested = compare_step(
                    ref,
                    record,
                    "cutoff-below-stock-minimum",
                    "owner",
                    rejected,
                    call,
                    lambda h: ref.read(field, ref.n, at=h),
                    False,
                )
                assert tested["directError"] == "ActivityCutoffTooLow" and tested["before"] == tested["after"]
                value = minimum + 1
        if name in ("kappa", "activity_cutoff"):
            words = [
                "call",
                call,
                "--args",
                json.dumps({"netuid": ref.n, method: value}),
                "--signer",
                "coldkey",
                "--no-mev-shield",
            ]
            if root:
                words.append("--sudo")
        else:
            words = [
                "sudo",
                "set",
                "--netuid",
                str(ref.n),
                "--name",
                name,
                "--value",
                str(value),
                "--no-mev-shield",
            ]

        def snapshot(h):
            fields = {"stored": ref.read(field, ref.n, at=h)}
            if name == "activity_cutoff":
                tempo = ref.read("Tempo", ref.n, at=h)
                factor = ref.read("ActivityCutoffFactorMilli", ref.n, at=h)
                fields.update(tempo=tempo, factorMilli=factor, epochCutoff=max(1, tempo * factor // 1000))
            return fields

        step = compare_step(ref, record, "setter-" + name, "owner", words, call, snapshot)
        assert step["after"]["stored"] == value and step["before"]["stored"] != value, step
    call = "AdminUtils.sudo_set_kappa"
    words = [
        "call",
        call,
        "--args",
        json.dumps(dict(netuid=ref.n, kappa=128)),
        "--signer",
        "coldkey",
        "--no-mev-shield",
    ]
    r = compare_step(
        ref,
        record,
        "kappa-without-root",
        "owner",
        words,
        call,
        lambda h: ref.read("Kappa", ref.n, at=h),
        False,
    )
    assert r["before"] == r["after"]


def handoff(ref, record):
    old = ref.keys["miner"][0].ss58_address
    dest = ref.keys["first"][0].ss58_address
    other = ref.keys["second"][0].ss58_address
    subnet = ref.once("custody-subnet", lambda: ref.command("miner", "subnet", "create"))["data"]["netuid"]
    ref.on_chain(
        ref.once(
            "fund-destination",
            lambda: ref.command("owner", "wallet", "transfer", "--dest", dest, "--amount", "2"),
        )
    )
    for method, field, duration in [
        ("announcement", "ColdkeySwapAnnouncementDelay", 45),
        ("reannouncement", "ColdkeySwapReannouncementDelay", 64),
    ]:
        call = "AdminUtils.sudo_set_coldkey_swap_" + method + "_delay"
        words = [
            "call",
            call,
            "--args",
            json.dumps(dict(duration=duration)),
            "--sudo",
            "--signer",
            "coldkey",
            "--no-mev-shield",
        ]
        r = compare_step(
            ref, record, "swap-" + method + "-delay", "owner", words, call, lambda h: ref.read(field, at=h)
        )
        assert r["after"] == duration

    def snapshot(h):
        def free(key):
            return ref.st.query(("System", "Account"), [key], block=h)["data"]["free"]

        return dict(
            announcement=ref.read("ColdkeySwapAnnouncements", old, at=h),
            dispute=ref.read("ColdkeySwapDisputes", old, at=h),
            reserved=ref.read("ColdkeySwapReservedDestination", old, at=h),
            reservedBy=ref.read("ColdkeySwapDestinationReservations", dest, at=h),
            subnetOwner=ref.read("SubnetOwner", subnet, at=h),
            hotkeyOwner=ref.read("Owner", ref.hot("miner"), at=h),
            oldFree=free(old),
            newFree=free(dest),
        )

    def act(label, who, method, words, ok=True):
        return compare_step(ref, record, label, who, words, "SubtensorModule." + method, snapshot, ok)

    def raw(label, who, method, params=None, root=False, ok=True):
        words = [
            "call",
            "SubtensorModule." + method,
            "--args",
            json.dumps(params or {}),
            "--signer",
            "coldkey",
            "--no-mev-shield",
        ]
        return act(label, who, method, words + (["--sudo"] if root else []), ok)

    def announce(label):
        row = act(
            label,
            "miner",
            "announce_coldkey_swap_v2",
            ["wallet", "announce-coldkey-swap", "--new-coldkey", dest, "--no-mev-shield"],
        )
        assert (
            row["after"]["reserved"] == dest
            and row["after"]["reservedBy"] == old
            and row["after"]["subnetOwner"] == old
        )
        return row

    def execute(label, address, ok):
        return act(
            label,
            "miner",
            "swap_coldkey_announced",
            ["wallet", "swap-coldkey", "--new-coldkey", address, "--no-mev-shield"],
            ok,
        )

    def preserved(row):
        for name in (
            "announcement",
            "dispute",
            "reserved",
            "reservedBy",
            "subnetOwner",
            "hotkeyOwner",
            "newFree",
        ):
            assert row["before"][name] == row["after"][name], (name, row)

    announce("announce-before-dispute")
    failed = execute("execute-too-early", dest, False)
    preserved(failed)
    r = raw("dispute", "miner", "dispute_coldkey_swap")
    assert r["after"]["dispute"] == r["height"]
    r = raw("reset-keep-locked", "owner", "reset_coldkey_swap_keep_locked", dict(coldkey=old), root=True)
    assert (
        r["after"]["dispute"] == 0 and r["after"]["reserved"] is None and r["after"]["announcement"] is None
    )
    r = raw("reset-unlock", "owner", "reset_coldkey_swap", dict(coldkey=old), root=True)
    assert r["after"]["dispute"] is None
    announced = announce("announce-before-release")
    r = raw("release-reservation", "first", "release_own_coldkey_swap_destination_reservation")
    assert r["after"]["reserved"] is None and r["after"]["reservedBy"] is None and r["after"]["announcement"]
    wait_until(
        ref.height,
        lambda h: h >= announced["after"]["announcement"][0] + 64,
        "clearance of released reservation",
        240,
    )
    r = raw("clear-announcement", "miner", "clear_coldkey_swap_announcement")
    assert r["after"]["announcement"] is None and r["after"]["subnetOwner"] == old
    announced = announce("announce-final")
    wait_until(ref.height, lambda h: h >= announced["after"]["announcement"][0], "final swap delay", 240)
    failed = execute("wrong-destination", other, False)
    preserved(failed)
    r = execute("swap-complete", dest, True)
    assert r["before"]["subnetOwner"] == old and r["after"]["subnetOwner"] == dest
    assert r["before"]["hotkeyOwner"] == old and r["after"]["hotkeyOwner"] == dest
    assert r["after"]["announcement"] is None and r["after"]["reserved"] is None
    assert r["after"]["oldFree"] == 0 and r["after"]["newFree"] > r["before"]["newFree"]


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("section", choices=("all", "setup", "grading", "handoff", "settings"))
    p.add_argument("--btcli", required=True, type=Path)
    p.add_argument("--home", type=Path, help="private fixture directory for a single section")
    p.add_argument("--port", type=int, help="disposable stock node loopback port for a single section")
    p.add_argument("--output", required=True, type=Path)
    args = p.parse_args()
    if args.section == "all":
        if args.port or args.home:
            p.error("all starts its own disposable node")
        args.output.mkdir(exist_ok=False, parents=True)
        with (
            tempfile.TemporaryDirectory(prefix="btcli-private-partials-") as tmp,
            official_node("btcli-v42-partials-" + secrets.token_hex(4), cached=True) as port,
        ):
            ref = Reference(port, Path(tmp), args.btcli)
            for section in ("grading", "handoff", "settings"):
                run(ref, section, args.output / (section + ".json"))
    else:
        if not args.home or not args.port:
            p.error("a single section requires --home and --port")
        run(Reference(args.port, args.home, args.btcli), args.section, args.output)
