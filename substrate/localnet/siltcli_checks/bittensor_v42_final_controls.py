"""Exercise the final five partial controls on the pinned local Subtensor chain."""

import argparse
import json
import secrets
import tempfile
from pathlib import Path
import time

from bittensor_delegated_payout import Reference
from bittensor_market_grade_edges import submit
from bittensor_payout import position
from bittensor_reference import official_node, wait_until
from bittensor_v42_partials import observe, receipt


def exercise(ref, out):
    result = {
        k: ref.report[k]
        for k in ("spec", "genesis", "image", "runtimeCodeHash", "cli", "accounts")
    }
    result["cases"] = {}
    if out.exists():
        previous = json.loads(out.read_text())
        assert previous["genesis"] == result["genesis"]
        result = previous
    rows = result["cases"]

    def save(label, row):
        rows[label] = row
        out.write_text(json.dumps(result, indent=2) + "\n")
        print(label, flush=True)
        return row

    def admin(label, method, fields, snapshot, ok=True):
        if label in rows:
            return rows[label]
        call = "AdminUtils.sudo_" + method

        def send():
            for _ in range(10):
                v = ref.raw("owner", call, fields, sudo=True, hot=False, ok=None)
                if v.get("extrinsic_id"):
                    return v
                if (v.get("error") or {}).get("name") not in (
                    "BadProof",
                    "AncientBirthBlock",
                ):
                    raise ValueError((call, v))
                time.sleep(0.4)
            raise TimeoutError(call)

        tx = ref.once(label, send)
        row = receipt(ref, dict(tx, success=True))
        outcome = next(
            ev["fields"]["sudo_result"] for ev in row["events"] if ev["name"] == "Sudid"
        )
        assert ("Ok" in outcome) == ok and ("Err" in outcome) != ok, (label, outcome)
        h = row["height"]
        row.update(inner=outcome, before=snapshot(h - 1), after=snapshot(h))
        return save(label, row)

    def direct(label, who, call, args, snapshot, ok, command=None):
        if label in rows:
            return rows[label]
        prior = ref.height()
        tx = ref.once(
            label, lambda: command() if command else submit(ref, who, call, args)
        )
        row = observe(ref, tx, prior, ref.keys[who][0].ss58_address, call)
        assert row["success"] == ok, (label, tx)
        h = row["height"]
        row.update(before=snapshot(h - 1), after=snapshot(h))
        if tx.get("error"):
            row["reason"] = tx["error"]
        return save(label, row)

    def delay(h):
        return ref.read("StartCallDelay", at=h)

    admin("start-delay", "set_start_call_delay", dict(delay=36), delay)
    tx = ref.once("create", lambda: ref.command("owner", "subnet", "create"))
    n = ref.n = tx["data"]["netuid"]
    ref.on_chain(tx)
    born = tx["data"]["registered_at_block"]
    assert born == ref.read("NetworkRegisteredAt", n, at=ref.height())
    result["netuid"] = n

    def launch(h):
        return dict(
            registered=ref.read("NetworkRegisteredAt", n, at=h),
            delay=delay(h),
            first=ref.read("FirstEmissionBlockNumber", n, at=h),
        )

    start = "SubtensorModule.start_call"

    def probe(who, h):
        ref.st.connect()
        raw = ref.st._client._substrate.raw
        wallet = ref.keys[who][0]
        nonce = ref.st.query(("System", "Account"), [wallet.ss58_address], block=h)[
            "nonce"
        ]
        call = ref.st._call(
            raw.compose_call("SubtensorModule", "start_call", {"netuid": n})
        )
        signature = ref.st._call(
            raw.sign_without_nonce_tracking(
                call, wallet, nonce=nonce, era={"current": h - 2, "period": 256}
            )
        )
        b = ref.rpc("chain_getBlockHash", h)
        return dict(
            height=h,
            hash=b,
            signer=who,
            apply=ref.rpc(
                "state_call", "BlockBuilder_apply_extrinsic", signature.data_hex, b
            ),
            state=launch(h),
        )

    if "activation-boundary" not in rows:
        eligible = born + 36
        wait_until(
            ref.height,
            lambda h: h >= eligible + 1,
            "unstarted activation boundary",
            150,
        )
        samples = [probe("owner", h) for h in (eligible - 1, eligible, eligible + 1)]
        other = probe("miner", eligible)
        assert [s["apply"] == "0x0000" for s in samples] == [False, True, True], samples
        assert (
            all(s["state"]["first"] is None for s in samples)
            and other["apply"] != "0x0000"
        )
        save(
            "activation-boundary", dict(eligible=eligible, owner=samples, foreign=other)
        )
    started = direct(
        "owner-start",
        "owner",
        start,
        dict(netuid=n),
        launch,
        True,
        lambda: ref.net("owner", "sudo", "start"),
    )
    assert started["after"]["first"] == started["height"] + 1
    direct("duplicate-start", "owner", start, dict(netuid=n), launch, False)

    for name, params in (
        ("admin_freeze_window", dict(window=0)),
        ("immunity_period", dict(netuid=n, immunity_period=0)),
        ("max_registrations_per_block", dict(netuid=n, max_registrations_per_block=20)),
        (
            "target_registrations_per_interval",
            dict(netuid=n, target_registrations_per_interval=100),
        ),
    ):
        tx = ref.config("setup-" + name, "sudo_set_" + name, **params)
        ref.on_chain(tx)

    actors = ("owner", "miner", "validator")

    def roster(h):
        b = ref.rpc("chain_getBlockHash", h)
        return dict(
            count=ref.read("SubnetworkN", n, at=h),
            capacity=ref.read("MaxAllowedUids", n, at=h),
            minimum=ref.read("MinAllowedUids", n, at=h),
            mode=ref.read("SubnetEpochConsensus", n, at=h),
            target=ref.read("NullPruningTarget", n, at=h),
            uids={who: ref.read("Uids", n, ref.hot(who), at=h) for who in actors},
            stake={
                who: position(
                    ref.rpc, n, ref.hot(who), ref.keys[who][0].ss58_address, b
                )
                for who in actors
            },
        )

    def register(who, hot):
        return submit(
            ref,
            who,
            "SubtensorModule.register_limit",
            dict(netuid=n, hotkey=hot, limit_price=100 * 10**9),
        )

    for who in actors[1:]:
        joined = ref.once("join-" + who, lambda: register(who, ref.hot(who)))
        assert joined["success"]
        ref.on_chain(joined)
        staked = ref.once(
            "stake-" + who,
            lambda: ref.net(
                who,
                "stake",
                "add",
                "--hotkey",
                ref.hot(who),
                "--amount-tao",
                "1",
                "--no-mev-shield",
            ),
        )
        ref.on_chain(staked)

    def limits(h):
        return dict(
            maximum=ref.read("MaxMechanismCount", at=h),
            count=ref.read("MechanismCountCurrent", n, at=h),
            split=ref.read("MechanismEmissionSplit", n, at=h),
        )

    def uid(label, method, args, ok=True):
        return admin(label, method, dict(netuid=n, **args), roster, ok)

    uid(
        "min-equals-population", "set_min_allowed_uids", dict(min_allowed_uids=3), False
    )
    uid("set-minimum", "set_min_allowed_uids", dict(min_allowed_uids=2))
    uid("ordinary-capacity", "set_max_allowed_uids", dict(max_allowed_uids=80))
    uid("below-floor", "trim_to_max_allowed_uids", dict(max_n=1), False)
    uid("batch-in-yuma", "trim_null_uids_batch", dict(target=2), False)
    trimmed = uid("trim-yuma", "trim_to_max_allowed_uids", dict(max_n=2))
    assert (
        trimmed["before"]["count"] == 3
        and trimmed["after"]["count"] == 2
        and trimmed["after"]["uids"]["owner"] == 0
    )
    removed = [who for who in actors[1:] if trimmed["after"]["uids"][who] is None]
    assert len(removed) == 1 and trimmed["after"]["stake"][removed[0]] > 0

    def maximum(label, value, ok=True):
        return admin(
            label,
            "set_max_mechanism_count",
            dict(max_mechanism_count=value),
            limits,
            ok,
        )

    maximum("max-zero", 0, False)
    maximum("max-sixteen", 16)
    maximum("max-seventeen", 17, False)
    admin(
        "enable-two", "set_mechanism_count", dict(netuid=n, mechanism_count=2), limits
    )
    admin(
        "split-two",
        "set_mechanism_emission_split",
        dict(netuid=n, maybe_split=[32768, 32767]),
        limits,
    )
    lowered = maximum("lower-global-to-one", 1)
    assert lowered["after"] == dict(maximum=1, count=2, split=[32768, 32767])
    admin(
        "above-new-limit",
        "set_mechanism_count",
        dict(netuid=n, mechanism_count=3),
        limits,
        False,
    )
    single = admin(
        "retire-second",
        "set_mechanism_count",
        dict(netuid=n, mechanism_count=1),
        limits,
    )
    assert single["after"]["count"] == 1

    uid("switch-null", "set_epoch_consensus", dict(mode="Null"))
    uid("reopen-capacity", "set_max_allowed_uids", dict(max_allowed_uids=80))
    fill_and_trim(ref, uid, n)
    if "enroll-null-fixture" not in rows:
        batches = [ref.report["operations"][f"fill-{i}"] for i in range(0, 65, 5)]
        assert [u for batch in batches for u in batch["uids"]] == list(range(2, 67))
        save(
            "enroll-null-fixture",
            dict(signer="miner", method="Utility.batch_all", batches=batches),
        )
    for label, call, fields, snapshot in (
        (
            "foreign-minimum",
            "set_min_allowed_uids",
            dict(netuid=n, min_allowed_uids=1),
            roster,
        ),
        ("foreign-trim", "trim_to_max_allowed_uids", dict(netuid=n, max_n=2), roster),
        ("foreign-null-trim", "trim_null_uids_batch", dict(netuid=n, target=2), roster),
        (
            "foreign-max-mechanisms",
            "set_max_mechanism_count",
            dict(max_mechanism_count=5),
            limits,
        ),
        ("foreign-start-delay", "set_start_call_delay", dict(delay=100), delay),
    ):
        wrong = direct(
            label, "miner", "AdminUtils.sudo_" + call, fields, snapshot, False
        )
        if snapshot is roster:
            assert all(
                wrong["before"][k] == wrong["after"][k]
                for k in ("count", "capacity", "minimum", "target", "uids", "mode")
            )
        else:
            assert wrong["before"] == wrong["after"]
    return result


def fill_and_trim(ref, uid, n):
    from bittensor.sp_core import Keypair
    from bittensor_market_grade_edges import signed_events

    # Enroll independent dev hotkeys on one funded test coldkey. Bound the weight per block.
    for i in range(0, 65, 5):
        keys = [
            Keypair.create_from_uri(f"//LocalTrimFixture//{j}").ss58_address
            for j in range(i, i + 5)
        ]
        calls = [
            {
                "SubtensorModule": {
                    "register_limit": dict(
                        netuid=n, hotkey=hot, limit_price=100 * 10**9
                    )
                }
            }
            for hot in keys
        ]

        def batch():
            tx = submit(ref, "miner", "Utility.batch_all", dict(calls=calls))
            assert tx.get("success"), tx
            height, events, _ = signed_events(ref, tx)
            assert sum(e["name"] == "NeuronRegistered" for e in events) == len(keys), (
                events
            )
            return dict(
                height=height,
                hash=tx["block_hash"],
                extrinsic=tx["extrinsic_id"],
                uids=[ref.read("Uids", n, k, at=height) for k in keys],
            )

        ref.once(f"fill-{i}", batch)
    uid("oversized-direct-null", "trim_to_max_allowed_uids", dict(max_n=2), False)
    a = uid("first-null-batch", "trim_null_uids_batch", dict(target=2))
    b = uid("second-null-batch", "trim_null_uids_batch", dict(target=2))
    for row, before, after, target in ((a, 67, 3, 2), (b, 3, 2, None)):
        assert (
            row["before"]["count"],
            row["after"]["count"],
            row["after"]["target"],
        ) == (before, after, target)
        progress = next(
            e["fields"] for e in row["events"] if e["name"] == "NullUidsPruningProgress"
        )
        assert progress["removed"] == before - after and progress["remaining"] == after
    uid("finished-null-batch", "trim_null_uids_batch", dict(target=2))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--port", type=int)
    p.add_argument("--home", type=Path)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    if a.port and a.home:
        exercise(Reference(a.port, a.home, a.btcli), a.output)
    elif a.port or a.home or a.output.exists():
        p.error(
            "supply a new output path, or both the running private fixture port and home"
        )
    else:
        with (
            tempfile.TemporaryDirectory() as tmp,
            official_node("bt-v42-final-" + secrets.token_hex(4), cached=True) as port,
        ):
            exercise(Reference(port, Path(tmp), a.btcli), a.output)
