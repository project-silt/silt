"""Run stock btcli against the pinned private Subtensor peer for Silt v42 comparisons."""

import argparse
import json
from pathlib import Path
import secrets
import tempfile

from bittensor_delegated_payout import Reference
from bittensor_reference import official_node


def dispatch_path(ref, tx):
    """Decode the exact finalized block position, including a Sudo inner call."""
    block = ref.st._call(
        ref.st._client._substrate.get_block(block_hash=tx["block_hash"])
    )
    index = int(tx["extrinsic_id"].split("-")[1])
    call = block["extrinsics"][index]["call"]
    path = []

    def visit(data):
        if isinstance(data, dict):
            if "call_module" in data and "call_function" in data:
                path.append(
                    dict(
                        call=data["call_module"] + "." + data["call_function"],
                        index=data["call_index"],
                    )
                )
            for value in data.values():
                visit(value)
        elif isinstance(data, (list, tuple)):
            for value in data:
                visit(value)

    visit(call)
    assert path, call
    return path


def exercise(ref, output):
    rows = {}
    report = {
        k: ref.report[k] for k in ("spec", "runtimeCodeHash", "genesis", "cli", "image")
    }
    report["commands"] = rows

    def write():
        output.write_text(json.dumps(report, indent=2) + "\n")

    def tx(label, words, check, who="owner"):
        result = ref.command(who, *words, ok=None)
        assert result.get("success"), result
        h = ref.on_chain(result)
        if "--sudo" in words:
            idx = int(result["extrinsic_id"].split("-")[1])
            sudid = [
                e["attributes"]
                for e in ref.st.query(("System", "Events"), block=h)
                if e["extrinsic_idx"] == idx
                and e["module_id"] == "Sudo"
                and e["event_id"] == "Sudid"
            ]
            assert len(sudid) == 1 and "Ok" in str(sudid[0]), sudid
        value = check(h)
        rows[label] = dict(
            command=list(words),
            signer=who,
            height=h,
            hash=result["block_hash"],
            index=result["extrinsic_id"],
            dispatch=dispatch_path(ref, result),
            state=value,
        )
        write()
        print(label, flush=True)
        return result

    def scalar(field, value):
        def check(h):
            old, new = (ref.read(field, ref.n, at=i) for i in (h - 1, h))
            assert new == value and old != new, (field, old, new, value)
            return {"before": old, "after": new}

        return check

    def transfer(h):
        who = ref.keys["first"][0].ss58_address
        old, new = [
            ref.st.query(("System", "Account"), [who], block=i)["data"]["free"]
            for i in (h - 1, h)
        ]
        assert new - old == 5_000_000_000
        return {"recipientIncrease": new - old}

    tx(
        "transfer",
        [
            "wallet",
            "transfer",
            "--dest",
            ref.keys["first"][0].ss58_address,
            "--amount",
            "5",
        ],
        transfer,
    )
    created = ref.command("owner", "subnet", "create")
    h = ref.on_chain(created)
    ref.n = created["data"]["netuid"]
    assert ref.read("SubnetOwner", ref.n, at=h) == ref.keys["owner"][0].ss58_address
    rows["create"] = dict(
        command=["subnet", "create"],
        height=h,
        hash=created["block_hash"],
        netuid=ref.n,
        dispatch=dispatch_path(ref, created),
    )
    write()
    ref.config("fixture-freeze-window", "sudo_set_admin_freeze_window", window=0)
    n = ["--netuid", str(ref.n)]

    def identity(name, description):
        def check(h):
            v = ref.st.at(h).read("subnet_identity", netuid=ref.n)
            assert v["subnet_name"] == name and v["description"] == description, v
            return v

        return check

    actions = [
        (
            "identity-edit",
            [
                "sudo",
                "set-identity",
                *n,
                "--name",
                "Parity",
                "--description",
                "private",
            ],
            identity("Parity", "private"),
        ),
        (
            "identity-replace",
            ["tx", "set-subnet-identity", *n, "--subnet-name", "Replaced"],
            identity("Replaced", ""),
        ),
    ]
    for name, field, value in (
        ("serving_rate_limit", "ServingRateLimit", 3),
        ("weights_version", "WeightsVersionKey", 6),
        ("min_allowed_weights", "MinAllowedWeights", 2),
        ("commit_reveal_period", "RevealPeriodEpochs", 2),
    ):
        actions.append(
            (
                name,
                ["sudo", "set", *n, "--name", name, "--value", str(value)],
                scalar(field, value),
            )
        )
    for label, words, check in actions:
        try:
            tx(label, words, check)
        except (RuntimeError, ValueError, AssertionError, KeyError) as e:
            rows[label] = dict(command=words, error=str(e)[:1300])
            write()

    # Fund the registered hotkey to pay its endpoint publication fee.
    ref.on_chain(
        ref.command(
            "owner", "wallet", "transfer", "--dest", ref.hot("owner"), "--amount", "1"
        )
    )
    for label, words, field, port in [
        (
            "axon-tls",
            [
                "axon",
                "set",
                *n,
                "--ip",
                "192.0.2.8",
                "--port",
                "8091",
                "--tls",
                "--certificate",
                "0x01" + "ab" * 32,
            ],
            "Axons",
            8091,
        ),
        (
            "axon-tls-tx",
            [
                "tx",
                "serve-axon-tls",
                *n,
                "--ip",
                "192.0.2.8",
                "--port",
                "8092",
                "--certificate",
                "0x01" + "bc" * 32,
            ],
            "Axons",
            8092,
        ),
        (
            "prometheus",
            ["tx", "serve-prometheus", *n, "--ip", "192.0.2.9", "--port", "9001"],
            "Prometheus",
            9001,
        ),
    ]:

        def endpoint(h):
            value = ref.read(field, ref.n, ref.hot("owner"), at=h)
            assert value["port"] == port and value["block"] == h, value
            return value

        try:
            tx(label, words, endpoint)
        except (RuntimeError, ValueError, AssertionError, KeyError) as e:
            rows[label] = dict(command=words, error=str(e)[:1300])
            write()

    from bittensor_v42_settings import settings

    settings(ref, tx, rows, write)
    answer = ref.command("owner", "sudo", "get-identity", ref.n, sign=False)
    assert answer == rows["identity-replace"]["state"]
    rows["identity-read"] = dict(command=["sudo", "get-identity", ref.n], state=answer)
    write()
    failures = [k for k, v in rows.items() if "error" in v]
    if failures:
        raise AssertionError(f"Private btcli commands failed: {failures}")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--btcli", type=Path, required=True)
    p.add_argument("--output", type=Path, required=True)
    a = p.parse_args()
    with (
        tempfile.TemporaryDirectory(prefix="btcli-private-parity-") as d,
        official_node("btcli-v42-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(d), a.btcli), a.output)
