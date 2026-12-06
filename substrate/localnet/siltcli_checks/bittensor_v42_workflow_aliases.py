"""Exercise stock aliases for the remaining comparable wallet, child-allocation, and stake workflows."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time

from bittensor.wallet import Wallet
from bittensor_delegated_payout import Reference
from bittensor_reference import official_node
from bittensor_v42_child_controls import setup
from bittensor_v42_partials import receipt

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"


def exercise(ref, out, section):
    n = setup(ref)
    net = ["--netuid", str(n)]
    workers = {who: ref.hot(who) for who in ("owner", "miner", "validator")}
    capture = {k: ref.report[k] for k in ("spec", "genesis", "runtimeCodeHash", "image", "cli")}
    rows = capture["commands"] = {}
    capture["netuid"] = n
    capture["section"] = section
    tree = json.loads((BASE / "silt42-cli-trees.json").read_bytes())["btcli"]
    bypath = {r["path"]: r["handler"] for r in tree}

    def aliases(path):
        return [p for p, h in bypath.items() if h == bypath[path]]

    def save():
        out.write_text(json.dumps(capture, indent=2) + "\n")

    env = {k: v for k, v in os.environ.items() if not k.startswith("BT_")}
    env.update(HOME=str(ref.home), XDG_CONFIG_HOME=str(ref.home / "config"))
    if section != "operations":
        for i, path in enumerate(aliases("wallet new-hotkey")):
            name = "extra" + str(i)
            words = [*path.split(), "--wallet-hotkey", name]
            proc = subprocess.run(
                [ref.cli, *words, *ref.base, "--wallet", "owner", "--json"],
                capture_output=True,
                stdin=subprocess.DEVNULL,
                env=env,
                timeout=45,
            )
            assert not proc.returncode, (path, proc.returncode)
            w = Wallet("owner", hotkey=name, path=str(ref.home / "wallets"))
            rows[path] = dict(command=words, kind="local", publicHotkey=w.hotkey.ss58_address)

    def act(path, who, opts, read=None):
        words = [*path.split(), *opts]
        before = ref.height()
        for i in range(3):
            result = ref.command(who, *words, ok=None)
            err = result.get("error", {})
            if (
                result.get("extrinsic_id")
                or not isinstance(err, dict)
                or err.get("name") not in ("BadProof", "AncientBirthBlock")
            ):
                break
            time.sleep(0.4)
        if result.get("extrinsic_id"):
            row = receipt(ref, result)
            if read:
                row["before"], row["after"] = [read(h) for h in (row["height"] - 1, row["height"])]
            if not row["success"]:
                row["reason"] = str(result.get("error") or result.get("message"))
        elif result.get("error") or result.get("success") is False:
            reason = str(result.get("error") or result.get("message"))
            assert not any(
                w in reason.lower()
                for w in (
                    "unrecognized argument",
                    "no such option",
                    "missing option",
                    "invalid value for",
                )
            ), (path, reason)
            row = dict(kind="refusal", reason=reason, fromHeight=before, throughHeight=ref.height())
        else:
            row = dict(kind="operation", result=result, observedAt=ref.height())
        rows[path] = dict(command=words, **row)
        save()
        print(path, flush=True)

    def group(path, who, opts, read=None):
        for p in aliases(path):
            act(p, who, opts, read)

    if section != "operations":

        def children(h):
            return dict(
                active=ref.read("ChildKeys", workers["owner"], n, at=h),
                pending=ref.read("PendingChildKeys", n, workers["owner"], at=h),
            )

        child = [
            *net,
            "--hotkey",
            workers["owner"],
            "--children",
            json.dumps([[0.25, workers["miner"]]]),
        ]
        group("stake child set", "owner", child, children)
        group("tx set-children", "owner", child, children)
        group("stake child revoke", "owner", [*net, "--hotkey", workers["owner"]], children)

        def childtake(h):
            return ref.read("ChildkeyTake", workers["miner"], n, at=h)

        for target in ("stake child take", "tx set-childkey-take"):
            group(target, "miner", [*net, "--hotkey", workers["miner"], "--take", "0.03"], childtake)

        def take(h):
            return ref.st.at(h).read("delegate_take", hotkey_ss58=workers["miner"])

        for target, val in (
            ("sudo set-take", "0.05"),
            ("tx set-take", "0.04"),
            ("tx decrease-take", "0.03"),
            ("tx increase-take", "0.06"),
        ):
            group(target, "miner", ["--hotkey", workers["miner"], "--take", val], take)
        group(
            "tx set-mechanism-count",
            "owner",
            [*net, "--mechanism-count", "2"],
            lambda h: ref.st.at(h).read("mechanism_count", netuid=n),
        )
        group("tx associate-hotkey", "miner", ["--hotkey", workers["miner"]])
        if section == "policy":
            capture["complete"] = True
            return save()
    for path in aliases("wallet register"):
        words = [*path.split(), "--key", "both"]
        proc = subprocess.run(
            [ref.cli, *words, *ref.base, "--wallet", "owner"],
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=60,
        )
        message = "These standard keys do not require hashed-account registration."
        assert proc.returncode == 0 and message in (proc.stdout + proc.stderr), (path, proc.returncode)
        rows[path] = dict(command=words, kind="local", result=message)
    save()
    group("tx commit-weight-hash", "owner", [*net, "--commit-hash", "0x" + "27" * 32])
    group(
        "tx reveal-weights",
        "owner",
        [*net, "--uids", "[0]", "--weights", "[1]", "--salt", "[3]", "--version-key", "0"],
    )
    group("tx swap-coldkey-announced", "owner", ["--new-coldkey", ref.keys["first"][0].ss58_address])
    from bittensor_payout import position

    def balance(h):
        return position(
            ref.rpc,
            n,
            workers["owner"],
            ref.keys["owner"][0].ss58_address,
            ref.rpc("chain_getBlockHash", h),
        )

    group(
        "tx add-stake-limit",
        "owner",
        [
            *net,
            "--hotkey",
            workers["owner"],
            "--amount-tao",
            "1",
            "--limit-price-rao",
            "10000000000",
            "--no-mev-shield",
        ],
        balance,
    )
    group(
        "tx remove-stake-limit",
        "owner",
        [
            *net,
            "--hotkey",
            workers["owner"],
            "--amount-alpha",
            "0.01",
            "--limit-price-rao",
            "1",
            "--no-mev-shield",
        ],
        balance,
    )
    act(
        "st remove",
        "owner",
        [*net, "--hotkey", workers["owner"], "--amount-alpha", "0.01", "--no-mev-shield"],
        balance,
    )
    group(
        "stake move",
        "owner",
        [
            "--origin-netuid",
            str(n),
            "--dest-netuid",
            str(n),
            "--origin-hotkey",
            workers["owner"],
            "--dest-hotkey",
            workers["miner"],
            "--amount-alpha",
            "0.01",
            "--no-mev-shield",
        ],
        balance,
    )
    act(
        "su set",
        "owner",
        [*net, "--name", "serving_rate_limit", "--value", "2"],
        lambda h: ref.read("ServingRateLimit", n, at=h),
    )
    fresh = ref.command("owner", "s", "create", ok=None)
    if fresh.get("success"):
        row = receipt(ref, fresh)
        added = fresh["data"]["netuid"]
        assert ref.read("SubnetOwner", added, at=row["height"]) == ref.keys["owner"][0].ss58_address
        rows["s create"] = dict(command=["s", "create"], netuid=added, **row)
        act(
            "su start",
            "owner",
            ["--netuid", str(added)],
            lambda h: ref.read("FirstEmissionBlockNumber", added, at=h),
        )
        act("s register", "validator", ["--netuid", str(added), "--no-mev-shield"])
        assert "must be submitted MEV-shielded" in rows["s register"]["reason"]
    else:
        raise ValueError(("s create", fresh))
    for path in ("overview",):
        proc = subprocess.run(
            [ref.cli, path, *ref.base, "--wallet", "owner", "--json"],
            capture_output=True,
            stdin=subprocess.DEVNULL,
            env=env,
            timeout=60,
        )
        assert not proc.returncode
        value = json.loads(proc.stdout)
        rows[path] = dict(
            command=[path],
            kind="read",
            outputSha256=hashlib.sha256(json.dumps(value, sort_keys=True).encode()).hexdigest(),
        )
    capture["complete"] = True
    save()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    p.add_argument("--section", choices=("all", "policy", "operations"), default="all")
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory() as tmp,
        official_node("bt-workflow-aliases-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), a.btcli), a.output, a.section)
