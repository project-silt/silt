"""Replay stock balance sweeps on a disposable, pinned spec-499 node using real btcli commands."""

import argparse
import hashlib
import json
from pathlib import Path
import secrets
import tempfile

from bittensor_delegated_payout import Reference
from bittensor_payout import account
from bittensor_reference import official_node, wait_until
from bittensor_v42_partials import receipt

UNIT = 10**9
SYSTEM_ACCOUNT = "0x26aa394eea5630e07c48ae0c9558cef7b99d880ec681799c0cf30e8886371da9"


def exercise(ref, output):
    payer = ref.keys["owner"][0].ss58_address
    sender = ref.keys["first"][0].ss58_address
    recipient = ref.keys["second"][0].ss58_address
    ed = ref.st.constant(("Balances", "ExistentialDeposit"))
    assert ed > 1
    result = {k: ref.report[k] for k in ("spec", "cli", "runtimeCodeHash", "genesis", "image")}
    result.update(
        existentialDepositRao=ed, accounts=dict(funder=payer, sender=sender, recipient=recipient), cases={}
    )

    def snapshot(h):
        block = ref.rpc("chain_getBlockHash", h)
        states = {}
        for name, address in (("sender", sender), ("recipient", recipient)):
            key = account(address)
            raw = ref.rpc(
                "state_getStorage",
                SYSTEM_ACCOUNT + hashlib.blake2b(key, digest_size=16).hexdigest() + key.hex(),
                block,
            )
            info = ref.st.query(("System", "Account"), [address], block=h)
            states[name] = dict(
                free=info["data"]["free"],
                nonce=info["nonce"],
                accountEntry=raw is not None,
                providers=info["providers"],
                consumers=info["consumers"],
                reserved=info["data"]["reserved"],
                frozen=info["data"]["frozen"],
            )
            assert states[name]["reserved"] == 0 and states[name]["frozen"] == 0
        return states

    def amount(rao):
        return f"{rao // UNIT}.{rao % UNIT:09d}"

    def execute(label, who, words, expected_call, success):
        prior = ref.height()
        for _ in range(5):
            tx = ref.command(who, *words, "--no-mev-shield", ok=None)
            err = tx.get("error") or {}
            if tx.get("extrinsic_id") or err.get("name") not in ("AncientBirthBlock", "BadProof"):
                break
        if tx.get("extrinsic_id"):
            row = receipt(ref, tx)
            assert any(item["call"] == expected_call for item in row["dispatch"]), row
            old, new = row["height"] - 1, row["height"]
            row["observation"] = "finalized extrinsic"
        else:
            assert tx.get("success") is False and err, tx
            floor = int(ref.rpc("chain_getHeader")["number"], 16) + 1
            new = wait_until(ref.height, lambda h: h >= floor, "finalized observation after refusal")
            old = prior
            row = dict(
                observation="refusal without inclusion",
                height=new,
                hash=ref.rpc("chain_getBlockHash", new),
                success=False,
                feeRao=0,
                events=[],
            )
        before, after = snapshot(old), snapshot(new)
        row.update(
            command=[*words, "--no-mev-shield"],
            signer=payer if who == "owner" else sender,
            recipientObserved=recipient,
            beforeHash=ref.rpc("chain_getBlockHash", old),
            before=before,
            after=after,
        )
        if err:
            row["reason"] = err.get("name", str(err))
        if row.get("index"):
            fee_events = [e for e in row["events"] if e["name"] == "TransactionFeePaid"]
            assert len(fee_events) == 1 and fee_events[0]["fields"]["who"] == row["signer"]
        else:
            assert before == after, (label, before, after)
        result["cases"][label] = row
        output.write_text(json.dumps(result, indent=2) + "\n")
        print(label, row.get("reason", ""), row["feeRao"], flush=True)
        assert row["success"] == success, (label, tx)
        return row

    def topup(label):
        prev = snapshot(ref.height())["sender"]
        value = UNIT - prev["free"]
        assert value > 0
        r = execute(
            label,
            "owner",
            ["wallet", "transfer", "--dest", sender, "--amount", amount(value)],
            "Balances.transfer_keep_alive",
            True,
        )
        assert r["after"]["sender"]["free"] == UNIT and r["after"]["sender"]["nonce"] == prev["nonce"]
        assert r["before"]["recipient"] == r["after"]["recipient"]
        return r

    def price(function, value):
        async def estimate():
            backend = ref.st._client._substrate
            call = await backend.raw.compose_call("Balances", function, dict(dest=recipient, value=value))
            fee = await backend.estimate_fee(call, ref.keys["first"][0])
            return fee.rao

        return ref.st._call(estimate())

    def transfer(label, words, method, ok):
        r = execute(label, "first", words, "Balances." + method, ok)
        before, after = r["before"], r["after"]
        moved = after["recipient"]["free"] - before["recipient"]["free"]
        assert after["recipient"]["nonce"] == before["recipient"]["nonce"]
        outgoing = [e["fields"] for e in r["events"] if e["module"] == "Balances" and e["name"] == "Transfer"]
        if ok:
            assert (
                len(outgoing) == 1
                and outgoing[0]["from"] == sender
                and outgoing[0]["to"] == recipient
                and outgoing[0]["amount"] == moved
            )
        else:
            assert moved == 0 and not outgoing and before["recipient"] == after["recipient"]
        if after["sender"]["accountEntry"]:
            assert after["sender"]["nonce"] == before["sender"]["nonce"] + int(bool(r.get("index"))), r
        else:
            assert after["sender"]["nonce"] == 0 and after["sender"]["free"] == 0
        dust = sum(
            e["fields"]["amount"]
            for e in r["events"]
            if e["module"] == "Balances" and e["name"] == "DustLost" and e["fields"]["account"] == sender
        )
        assert before["sender"]["free"] - after["sender"]["free"] == moved + r["feeRao"] + dust, (label, r)
        return r

    base = ["wallet", "transfer", "--dest", recipient]
    explicit = ["tx", "transfer", "--dest", recipient, "--no-keep-alive", "--amount"]
    fresh = topup("fund-fresh-sender")
    assert not fresh["before"]["sender"]["accountEntry"] and not fresh["before"]["recipient"]["accountEntry"]
    transfer("face-balance-refused", [*base, "--amount", "1"], "transfer_keep_alive", False)
    if snapshot(ref.height())["sender"]["free"] < UNIT:
        topup("restore-after-failure")
    fee = price("transfer_keep_alive", UNIT)
    transfer(
        "one-below-keep-alive", [*base, "--amount", amount(UNIT - fee - ed + 1)], "transfer_keep_alive", False
    )
    if snapshot(ref.height())["sender"]["free"] < UNIT:
        topup("restore-after-deposit-failure")
    exact = transfer(
        "explicit-keep-alive-boundary",
        [*base, "--amount", amount(UNIT - fee - ed)],
        "transfer_keep_alive",
        True,
    )
    assert exact["after"]["sender"]["free"] == ed and exact["feeRao"] == fee
    topup("fund-default-sweep")
    keep = transfer("wallet-default-sweep", [*base, "--all"], "transfer_all", True)
    assert keep["after"]["sender"]["free"] == ed and keep["after"]["sender"]["accountEntry"]
    transfer("deposit-only-refused", [*base, "--amount", amount(1)], "transfer_keep_alive", False)
    topup("fund-allow-death")
    fee = price("transfer_allow_death", UNIT)
    dust = transfer(
        "explicit-leave-one-rao", [*explicit, amount(UNIT - fee - 1)], "transfer_allow_death", True
    )
    assert not dust["after"]["sender"]["accountEntry"] and dust["feeRao"] == fee
    topup("refund-dead-account")
    exact = transfer(
        "explicit-allow-death-boundary", [*explicit, amount(UNIT - fee)], "transfer_allow_death", True
    )
    assert not exact["after"]["sender"]["accountEntry"] and exact["before"]["sender"]["nonce"] == 0
    topup("fund-full-sweep")
    full = transfer(
        "allow-death-sweep",
        ["tx", "transfer-all", "--dest", recipient, "--no-keep-alive"],
        "transfer_all",
        True,
    )
    assert not full["after"]["sender"]["accountEntry"] and full["before"]["sender"]["nonce"] == 0
    transfer("empty-source-refused", [*base, "--amount", amount(1)], "transfer_keep_alive", False)
    topup("refund-after-sweep")
    resumed = transfer("spend-after-refunding", [*base, "--amount", amount(1)], "transfer_keep_alive", True)
    assert resumed["before"]["sender"]["nonce"] == 0 and resumed["after"]["sender"]["nonce"] == 1

    # A new destination has to meet the deposit when its account is born.
    recipient = ref.hot("second")
    assert not snapshot(ref.height())["recipient"]["accountEntry"]
    fresh_dest = ["wallet", "transfer", "--dest", recipient, "--amount"]
    small = transfer("new-recipient-below-deposit", [*fresh_dest, amount(1)], "transfer_keep_alive", False)
    assert not small["after"]["recipient"]["accountEntry"] and small["feeRao"] > 0
    born = transfer("new-recipient-at-deposit", [*fresh_dest, amount(ed)], "transfer_keep_alive", True)
    assert born["after"]["recipient"]["accountEntry"] and born["after"]["recipient"]["free"] == ed


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--btcli", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    with (
        tempfile.TemporaryDirectory(prefix="btcli-sweep-") as tmp,
        official_node("btcli-v42-balances-" + secrets.token_hex(4), cached=True) as port,
    ):
        exercise(Reference(port, Path(tmp), args.btcli), args.output)
