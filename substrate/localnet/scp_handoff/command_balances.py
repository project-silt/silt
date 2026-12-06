"""Native last-balance transfers through the private v42 ML-DSA wallet and pinned RPC."""

import hashlib
import time

UNIT = 10**9
# FRAME twox128("Silt") followed by twox128("Free") or twox128("NextNonce").
SILT = "0x0934b225d29c10c315cd2a2b1fea992b"
FREE = SILT + "8706b3fd1947e099ac3e314b0d215d82"
NONCE = SILT + "12e495ea7eece5bcc21e4f4e74c53206"


def exercise(cli, tx, query, rpc, rows, record, native, submit_pinned, genesis):
    wallets = {name: cli(name, "wallet", "create", "--unencrypted") for name in ("sender", "recipient")}

    def head():
        return rpc("chain_getFinalizedHead")

    fee = query("Supply", head())["fee"]
    assert fee == 100_000

    def state(name, block):
        key = bytes.fromhex(wallets[name]["account"])
        suffix = hashlib.blake2b(key, digest_size=16).hexdigest() + key.hex()
        balance = rpc("state_getStorage", FREE + suffix, block)
        nonce = rpc("state_getStorage", NONCE + suffix, block)
        view = query({"Account": {"account": list(key)}}, block)
        for field, raw in (("free", balance), ("nonce", nonce)):
            decoded = 0 if raw is None else int.from_bytes(bytes.fromhex(raw[2:]), "little")
            assert decoded == view[field], (field, raw, view)
        return dict(
            free=view["free"],
            nonce=view["nonce"],
            freeEntry=balance is not None,
            nonceEntry=nonce is not None,
        )

    def snapshot(block):
        return {k: state(k, block) for k in wallets}

    def words(to, grains):
        whole, fraction = divmod(grains, UNIT)
        return ["wallet", "transfer", "--dest", wallets[to]["address"], "--amount", f"{whole}.{fraction:09d}"]

    def readback(h, block):
        parent = rpc("chain_getHeader", block)["parentHash"]
        return dict(parent=parent, before=snapshot(parent), after=snapshot(block))

    def fund(label, grains):
        data = tx(label, "funder", words("sender", grains), readback)
        before, after = data["before"], data["after"]
        assert after["sender"]["free"] - before["sender"]["free"] == grains
        assert (
            after["sender"]["nonce"] == before["sender"]["nonce"]
            and before["recipient"] == after["recipient"]
        )
        return data

    def send(label, grains):
        args = words("recipient", grains)
        quote = cli("sender", *args, "--dry-run")
        assert (
            quote["fee_grains"] == fee
            and quote["total_grains"] == fee + grains
            and quote["amount_grains"] == grains
        )
        data = tx(label, "sender", args, readback)
        before, after = data["before"], data["after"]
        assert before["sender"]["free"] - after["sender"]["free"] == grains + fee
        assert after["recipient"]["free"] - before["recipient"]["free"] == grains
        assert after["sender"]["nonce"] == before["sender"]["nonce"] + 1 and after["sender"]["nonceEntry"]
        assert before["recipient"]["nonce"] == after["recipient"]["nonce"]
        assert after["sender"]["freeEntry"]
        assert rows[label]["feeGrains"] == fee
        rows[label]["preview"] = {k: quote[k] for k in ("fee_grains", "amount_grains", "total_grains")}
        record()
        return after

    def refused(label, grains, signed=False):
        prior = head()
        before = snapshot(prior)
        args = words("recipient", grains)
        if signed:
            identity = wallets["recipient"]["account"]
            payload = dict(
                genesis=genesis,
                nonce=before["sender"]["nonce"],
                action={"Transfer": dict(to=list(bytes.fromhex(identity)), amount=grains)},
            )
            signature = native("sign", "/home/accounts/sender/wallet.key", data=payload)
            reply = submit_pinned(signature["extrinsic"])
            if before["sender"]["free"] >= fee:
                assert reply.get("result") == signature["extrinsic_hash"], reply
                height = int(rpc("chain_getHeader", prior)["number"], 16) + 1
                deadline = time.monotonic() + 90
                while time.monotonic() < deadline:
                    tip = int(rpc("chain_getHeader", head())["number"], 16)
                    while height <= tip:
                        block = rpc("chain_getBlockHash", height)
                        body = rpc("chain_getBlock", block)["block"]
                        if signature["extrinsic"] in body["extrinsics"]:
                            receipt = query(
                                {"Receipt": {"tx": list(bytes.fromhex(signature["tx_id"]))}}, block
                            )
                            error = bytes(receipt["error"]).decode()
                            assert error == "insufficient free balance" and receipt["fee"] == fee
                            assert (
                                receipt["account"] == list(bytes.fromhex(wallets["sender"]["account"]))
                                and receipt["nonce"] == payload["nonce"]
                            )
                            before = snapshot(body["header"]["parentHash"])
                            after = snapshot(block)
                            assert (
                                before["recipient"] == after["recipient"]
                                and after["sender"]["nonce"] == before["sender"]["nonce"] + 1
                            )
                            assert before["sender"]["free"] - after["sender"]["free"] == fee
                            rows[label] = dict(
                                observation="signed transfer failed at dispatch",
                                command=args,
                                signer="sender",
                                reason=error,
                                receipt=receipt,
                                txId=signature["tx_id"],
                                extrinsicHash=signature["extrinsic_hash"],
                                height=height,
                                hash=block,
                                feeGrains=fee,
                                prior=body["header"]["parentHash"],
                                before=before,
                                after=after,
                            )
                            record()
                            print(label, flush=True)
                            return
                        height += 1
                    time.sleep(0.5)
                raise TimeoutError(label)
            assert "result" not in reply and "error" in reply, reply
            error = str(reply["error"])
            assert "payment" in error.lower() or "inability to pay" in error.lower(), error
            details = dict(
                observation="signed transaction rejected at private node admission",
                extrinsicHash=signature["extrinsic_hash"],
            )
        else:
            try:
                cli("sender", *args, "--yes")
            except RuntimeError as exc:
                error = str(exc)
                assert "transfer requires" in error and "including" in error, error
            else:
                raise AssertionError("expected transfer refusal")
            details = dict(observation="wallet preflight refusal")
        deadline = time.monotonic() + 75
        block = head()
        while block == prior and time.monotonic() < deadline:
            time.sleep(0.5)
            block = head()
        assert block != prior
        after = snapshot(block)
        assert before == after
        rows[label] = dict(
            command=args,
            signer="sender",
            reason=error,
            feeGrains=0,
            prior=prior,
            observedAt=block,
            before=before,
            after=after,
            **details,
        )
        record()
        print(label, flush=True)

    fresh = fund("fund-fresh-sender", UNIT)
    assert not any(fresh["before"]["sender"].values()) and not any(fresh["before"]["recipient"].values())
    textual_sweep = [
        "wallet",
        "transfer",
        "--dest",
        wallets["recipient"]["address"],
        "--amount",
        "all",
        "--dry-run",
    ]
    try:
        cli("sender", *textual_sweep)
    except RuntimeError as exc:
        assert "enter a positive SILT amount" in str(exc), exc
        rows["all-amount-syntax"] = dict(
            command=textual_sweep, observation="CLI parser refusal", reason=str(exc)
        )
        record()
    else:
        raise AssertionError("expected the v42 explicit-amount CLI")
    refused("face-balance-refused", UNIT)
    refused("one-over-spendable-node", UNIT - fee + 1, signed=True)
    fund("restore-after-dispatch-failure", fee)
    end = send("leave-one-grain", UNIT - fee - 1)
    assert end["sender"]["free"] == 1
    refused("one-grain-cannot-cover-fee", 1)
    refused("below-fee-node-refusal", 1, signed=True)
    fund("restore-one-unit", UNIT - 1)
    end = send("drain-explicit-amount", UNIT - fee)
    assert end["sender"] == dict(free=0, nonce=3, freeEntry=True, nonceEntry=True)
    refused("drained-wallet-refused", 1)
    fund("fund-exactly-fee", fee)
    refused("fee-only-refused", 1)
    fund("add-one-grain", 1)
    wallets["recipient"] = cli("fresh-small-recipient", "wallet", "create", "--unencrypted")
    assert not any(state("recipient", head()).values())
    end = send("spend-after-refunding", 1)
    assert end["recipient"] == dict(free=1, nonce=0, freeEntry=True, nonceEntry=False)
    assert end["sender"] == dict(free=0, nonce=4, freeEntry=True, nonceEntry=True)
