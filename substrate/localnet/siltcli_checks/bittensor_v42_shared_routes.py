"""Run the remaining identically spelled wallet, subnet, staking and axon routes on stock spec 499."""

import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from bittensor_delegated_payout import Reference
from bittensor_reference import official_node, wait_until
from bittensor_v42_admission import registered_receipt
from bittensor_payout import position
from bittensor_v42_partials import receipt


def exercise(ref, out, section, start_height):
    capture = {k: ref.report[k] for k in ("spec", "genesis", "runtimeCodeHash", "cli", "image")}
    capture["section"] = section
    rows = capture["commands"] = {}

    def save():
        out.write_text(json.dumps(capture, indent=2) + "\n")

    hot = ref.hot("owner")
    cold = ref.keys["owner"][0].ss58_address

    def change(path, who, args, state, expected=None):
        words = [*path.split(), *args]
        for _ in range(10):
            v = ref.command(who, *words, ok=None)
            err = v.get("error", {})
            if (
                v.get("extrinsic_id")
                or not isinstance(err, dict)
                or err.get("name") not in ("BadProof", "AncientBirthBlock")
            ):
                break
            time.sleep(0.5)
        if not v.get("extrinsic_id"):
            assert expected and any(s.lower() in str(v.get("error")).lower() for s in expected), (
                path,
                v,
            )
            rows[path] = dict(
                command=words, kind="refusal", reason=str(v["error"]), observedAt=ref.height()
            )
        else:
            row = receipt(ref, v)
            if row["success"]:
                rows[path] = dict(command=words, state=state(row["height"], v), **row)
            else:
                assert expected and any(s.lower() in str(v.get("error")).lower() for s in expected), (
                    path,
                    v,
                )
                rows[path] = dict(command=words, reason=str(v["error"]), **row)
        save()
        print(path, flush=True)
        return v

    if section in ("all", "network"):
        # Save only public identity checks. btcli can display wallet recovery words at creation.
        from bittensor.wallet import Wallet

        wname = "private-create"
        e = {k: v for k, v in os.environ.items() if not k.startswith("BT_")}
        e.update(HOME=str(ref.home), XDG_CONFIG_HOME=str(ref.home / "config"))
        for path, subkey, extra in (
            ("wallet create", "default", ["--no-password"]),
            ("wallet new-hotkey", "second", []),
        ):
            argv = [*path.split(), *extra]
            proc = subprocess.run(
                [ref.cli, *argv, *ref.base, "--wallet", wname, "--wallet-hotkey", subkey, "--json"],
                text=True,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                env=e,
                timeout=45,
            )
            assert proc.returncode == 0, (path, proc.returncode)
            w = Wallet(wname, hotkey=subkey, path=str(ref.home / "wallets"))
            rows[path] = dict(
                command=argv,
                kind="local",
                publicHotkey=w.hotkey.ss58_address,
                publicColdkey=w.coldkeypub.ss58_address,
            )
        assert rows["wallet create"]["publicHotkey"] != rows["wallet new-hotkey"]["publicHotkey"]
        save()

        def born(h, v):
            networks = ref.st.at(h).read("subnets")
            assert networks
            return dict(count=len(networks), owner=cold)

        starts = ("sudo start", "hparams start", "tx start-call", "tx start_call")

        def netuids():
            return {
                int(row["netuid"] if isinstance(row, dict) else row.netuid)
                for row in ref.st.read("subnets")
            }

        for i, p in enumerate(
            ("subnets create", "tx register-subnet", "tx register_subnet", "subnet create")
        ):
            args = ["--hotkey", hot] if p.startswith("tx ") else []
            old = netuids()
            change(p, "owner", args, born)
            new = netuids() - old
            assert len(new) == 1, (p, new)
            n = new.pop()
            ref.n = n
            assert ref.read("SubnetOwner", n) == cold
            rows[p]["state"].update(netuid=n)

            def started(h, v):
                info = ref.st.at(h).read("subnet_start_schedule", netuid=n)
                info["first_emission_block"] = ref.read("FirstEmissionBlockNumber", n, at=h)
                assert info["first_emission_block"] is not None
                return info

            change(starts[i], "owner", ["--netuid", str(n)], started)
            if i == 0:
                first = n
        if section == "network":
            capture["complete"] = True
            return save()
    else:
        created = ref.command("owner", "subnet", "create")
        ref.on_chain(created)
        first = ref.n = created["data"]["netuid"]
        ref.on_chain(ref.net("owner", "sudo", "start"))
    n = ref.n = first
    net = ["--netuid", str(n)]
    if section in ("members", "all"):
        if start_height:
            wait_until(ref.height, lambda h: h >= start_height, "warmed local chain", 180)
        capture["memberStartHeight"] = ref.height()
        for i, (path, who) in enumerate(
            (
                ("subnets register", "miner"),
                ("tx burned-register", "validator"),
                ("tx burned_register", "first"),
            )
        ):
            if who == "first":
                ref.on_chain(
                    ref.command(
                        "owner",
                        "wallet",
                        "transfer",
                        "--dest",
                        ref.keys["first"][0].ss58_address,
                        "--amount-tao",
                        "2",
                    )
                )
            target = ref.hot(who)
            args = list(net)
            if path.startswith("tx "):
                args += ["--hotkey", target]
            if path == "subnets register":
                unshielded = [*path.split(), *args, "--no-mev-shield"]
                refused = ref.command(who, *unshielded, ok=None)
                assert "must be submitted MEV-shielded" in str(refused.get("error"))
                rows["unshielded registration"] = dict(
                    command=unshielded, kind="refusal", reason=refused["error"]
                )
                save()

            before = ref.height()
            assert ref.read("Uids", n, target, at=before) is None
            words = [*path.split(), *args]
            attempts = []
            for attempt in range(3):
                # Local manual seal advances rapidly; wait for the best/finalized gap to narrow before signing.
                ready = time.monotonic() + 6
                while (
                    time.monotonic() < ready
                    and int(ref.rpc("chain_getHeader")["number"], 16) - ref.height() > 3
                ):
                    time.sleep(0.08)
                result = ref.command(who, *words, ok=None)
                if result.get("extrinsic_id"):
                    ref.on_chain(result)
                deadline = int(ref.rpc("chain_getHeader")["number"], 16) + 20
                end = wait_until(
                    ref.height,
                    lambda h: h >= deadline or ref.read("Uids", n, target, at=h) is not None,
                    "inner registration or expired carrier",
                    75,
                )
                joined = ref.read("Uids", n, target, at=end)
                err = result.get("error")
                attempts.append(
                    dict(
                        cliIndex=result.get("extrinsic_id"),
                        reportedFeeTao=result.get("fee_tao"),
                        error=err,
                        observedAt=end,
                        joined=joined,
                    )
                )
                if joined is not None:
                    break
                if not isinstance(err, dict) or err.get("name") not in (
                    "BadProof",
                    "AncientBirthBlock",
                    "Invalid",
                ):
                    break
            if joined is not None:
                height, payment = registered_receipt(ref, n, who, before, end)
                rows[path] = dict(
                    command=words, **payment, state=dict(uid=joined, hotkey=target), attempts=attempts
                )
            else:
                assert err, (path, result, attempts)
                rows[path] = dict(
                    command=words,
                    kind="refusal",
                    reason=str(err),
                    attempts=attempts,
                    before=before,
                    after=end,
                    finalizedUid=joined,
                )
            save()
            print(path, flush=True)

        if section == "members":
            capture["complete"] = True
            return save()
    else:
        from bittensor_market_grade_edges import submit

        admitted = submit(
            ref,
            "miner",
            "SubtensorModule.register_limit",
            dict(netuid=n, hotkey=ref.hot("miner"), limit_price=100 * 10**9),
        )
        assert admitted.get("success"), admitted
        ref.on_chain(admitted)
    ref.on_chain(ref.config("open-admin-window", "sudo_set_admin_freeze_window", window=0))

    def setting(h, v):
        x = ref.read("ServingRateLimit", n, at=h)
        assert x == 0
        return x

    change("hparams set", "owner", [*net, "--name", "serving_rate_limit", "--value", "0"], setting)

    def endpoint(path, port, storage):
        args = [*net, "--ip", "192.0.2.8", "--port", str(port)]
        if "tls" in path:
            args += ["--certificate", "0x01" + "ab" * 32]

        def served(h, v):
            record = ref.read(storage, n, hot, at=h)
            assert record["port"] == port
            return record

        change(path, "owner", args, served)

    for i, path in enumerate(
        ("tx serve-axon", "tx serve_axon", "tx serve_axon_tls", "tx serve_prometheus")
    ):
        endpoint(path, 8000 + i, "Prometheus" if "prometheus" in path else "Axons")
    for i, path in enumerate(("axon reset", "tx reset-axon", "tx reset_axon")):
        if i:
            endpoint("tx serve-axon", 8100 + i, "Axons")

        def reset(h, v):
            value = ref.read("Axons", n, hot, at=h)
            assert (value["ip"], value["port"], value["protocol"]) == (0, 1, 4)
            return value

        change(path, "owner", net, reset)
    ref.on_chain(
        ref.command(
            "owner", "stake", "add", *net, "--hotkey", hot, "--amount-tao", "1", "--no-mev-shield"
        )
    )

    def staked(h, v):
        values = [position(ref.rpc, n, hot, cold, ref.rpc("chain_getBlockHash", i)) for i in (h - 1, h)]
        assert values[1] < values[0], values
        return dict(before=values[0], after=values[1])

    change(
        "stake remove",
        "owner",
        [*net, "--hotkey", hot, "--amount-alpha", "0.01", "--no-mev-shield"],
        staked,
    )
    change(
        "stake move",
        "owner",
        [
            "--origin-netuid",
            str(n),
            "--dest-netuid",
            str(n),
            "--origin-hotkey",
            hot,
            "--dest-hotkey",
            ref.hot("miner"),
            "--amount-alpha",
            "0.01",
            "--no-mev-shield",
        ],
        staked,
    )
    capture["complete"] = True
    save()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--section", choices=("all", "network", "members", "worker"), default="all")
    p.add_argument("--member-start-height", type=int, default=0)
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as tmp,
        official_node("bt-v42-shared-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), a.btcli), a.output, a.section, a.member_start_height)
