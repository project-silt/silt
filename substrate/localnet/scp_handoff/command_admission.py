"""Admission price, policy version, PoW and capacity on an active private v42 subnet."""

import hashlib
import time


def exercise(cli, tx, query, rpc, rows, record, native, submit, genesis, base, n, owner):
    def head():
        return rpc("chain_getFinalizedHead")

    def height(b):
        return int(rpc("chain_getHeader", b)["number"], 16)

    def network(block):
        return query({"Subnet": base}, block)["subnet"]

    def keypath(who):
        cold, _, hot = who.partition("/")
        return f"/home/accounts/{cold}" + (f"/hotkeys/{hot}" if hot else "") + "/wallet.key"

    wallets = {"owner": owner}
    for who in ("entrant", "worker", "extra"):
        wallets[who] = cli(who, "wallet", "create", "--unencrypted")
        wallets[who + "/default"] = cli(who + "/default", "wallet", "show")

    def key(who):
        return list(bytes.fromhex(wallets[who]["account"]))

    def funds(who, b):
        a = query({"Account": {"account": key(who)}}, b)
        return dict(free=a["free"], nonce=a["nonce"])

    def state(who, hot, b):
        net = network(b)
        neurons = query({"Neurons": base}, b)
        member = next(
            (
                dict(uid=r["uid"], hotkey=r["hotkey"], coldkey=r["coldkey"])
                for r in neurons
                if r["hotkey"] == key(hot)
            ),
            None,
        )
        return dict(
            payer=funds(who, b),
            owner=funds("owner", b),
            member=member,
            size=len(neurons),
            occupied=net["occupied"],
            version=net["version"],
            gate=net["rules"]["admission"],
        )

    for who in ("entrant", "worker", "worker/default", "extra"):
        tx(
            "fund-" + who,
            "funder",
            ["wallet", "transfer", "--dest", wallets[who]["address"], "--amount", "0.5"],
            lambda h, b, who=who: funds(who, b),
        )

    def signed(who, variant, data):
        b = head()
        nonce = funds(who, b)["nonce"]
        action = {"Paid": {"fee": "Native", "call": {"Subnet": {variant: data}}}}
        envelope = native("sign", keypath(who), data=dict(genesis=genesis, nonce=nonce, action=action))
        return dict(
            variant=variant,
            data=data,
            who=who,
            signedAt=b,
            height=height(b),
            nonce=nonce,
            envelope=envelope,
        )

    def publish(label, prepared, hot):
        who = prepared["who"]
        packet = prepared["envelope"]
        start = head()
        reply = submit(packet["extrinsic"])
        assert reply.get("result") == packet["extrinsic_hash"], reply
        h = height(start) + 1
        deadline = time.monotonic() + 100
        while time.monotonic() < deadline:
            tip = height(head())
            while h <= tip:
                b = rpc("chain_getBlockHash", h)
                body = rpc("chain_getBlock", b)["block"]
                if packet["extrinsic"] in body["extrinsics"]:
                    r = query({"Receipt": {"tx": list(bytes.fromhex(packet["tx_id"]))}}, b)
                    assert (
                        r["nonce"] == prepared["nonce"] and r["account"] == key(who) and r["fee"] == 100000
                    )
                    reason = bytes(r["error"]).decode() if r["error"] is not None else None
                    row = dict(
                        signer=who,
                        call=prepared["variant"],
                        params=prepared["data"],
                        signedAt=prepared["signedAt"],
                        signedHeight=prepared["height"],
                        submittedAt=start,
                        hash=b,
                        height=h,
                        extrinsicHash=packet["extrinsic_hash"],
                        txId=packet["tx_id"],
                        feeGrains=r["fee"],
                        dispatchError=reason,
                        before=state(who, hot, body["header"]["parentHash"]),
                        after=state(who, hot, b),
                    )
                    assert row["after"]["payer"]["nonce"] == row["before"]["payer"]["nonce"] + 1
                    rows[label] = row
                    record()
                    print(label, reason or "finalized", flush=True)
                    return row
                h += 1
            time.sleep(0.45)
        end = head()
        pending = rpc("author_pendingExtrinsics")
        raise TimeoutError(
            dict(
                case=label,
                submittedHeight=height(start),
                finalizedHeight=height(end),
                pending=packet["extrinsic"] in pending,
                nonceAtSigning=prepared["nonce"],
                nonceAtTimeout=funds(who, end)["nonce"],
                txId=packet["tx_id"],
            )
        )

    def gate(label, value):
        for attempt in range(12):
            net = network(head())
            rules = {**net["rules"], "admission": value}
            packet = signed("owner", "Edit", dict(id=base["asset"], version=net["version"], rules=rules))
            row = publish(label + "-attempt-" + str(attempt + 1), packet, "entrant/default")
            if row["dispatchError"] == "epoch policy can only change at a settled boundary":
                continue
            assert (
                row["dispatchError"] is None
                and row["after"]["gate"] == value
                and row["after"]["version"] == net["version"] + 1
            ), row
            rows[label] = rows.pop(label + "-attempt-" + str(attempt + 1))
            record()
            return row
        raise TimeoutError(label)

    def check_failed(row, reason):
        old, new = row["before"], row["after"]
        assert row["dispatchError"] and reason in row["dispatchError"], row
        assert old["payer"]["free"] - new["payer"]["free"] == row["feeGrains"]
        assert old["owner"] == new["owner"] and old["member"] == new["member"] is None
        assert (old["occupied"], old["size"]) == (new["occupied"], new["size"])

    def fee_gate(value):
        return {"Fee": dict(asset="Silt", amount=value, capacity=4)}

    def fee_packet(cap):
        net = network(head())
        return signed(
            "entrant",
            "BurnedRegister",
            dict(netuid=n, hotkey=key("entrant/default"), version=net["version"], max_burn=cap),
        )

    def compare_success(who, hot, h, b, charge, cold):
        parent = rpc("chain_getHeader", b)["parentHash"]
        old, new = state(who, hot, parent), state(who, hot, b)
        assert (
            new["payer"]["nonce"] == old["payer"]["nonce"] + 1
            and old["payer"]["free"] - new["payer"]["free"] == charge + 100000
        )
        assert new["owner"]["free"] - old["owner"]["free"] == charge
        assert old["member"] is None and new["member"]["coldkey"] == key(cold)
        assert new["size"] == old["size"] + 1 and new["occupied"] == old["occupied"] + 1
        return dict(before=old, after=new)

    gate("fee-policy", fee_gate(25_000_000))
    reg = ["subnet", "register", "--netuid", str(n), "--max-admission", "0.05"]
    packet = fee_packet(50_000_000)
    change = gate("lower-price", fee_gate(20_000_000))
    failed = publish("fee-price-fell", packet, "entrant/default")
    assert packet["height"] < change["height"] < failed["height"]
    check_failed(failed, "current epoch subnet version required")
    preview = cli("entrant", *reg, "--dry-run")
    packet = fee_packet(50_000_000)
    change = gate("raise-price", fee_gate(30_000_000))
    failed = publish("fee-price-changed", packet, "entrant/default")
    assert packet["height"] < change["height"] < failed["height"]
    check_failed(failed, "current epoch subnet version required")
    rows["fee-price-changed"]["preview"] = preview
    check_failed(
        publish("fee-over-cap", fee_packet(29_999_999), "entrant/default"), "exceeds the signed maximum"
    )
    tx(
        "fee-register",
        "entrant",
        reg,
        lambda h, b: compare_success("entrant", "entrant/default", h, b, 30_000_000, "entrant"),
    )
    gate("pow-policy", {"Pow": dict(bits=5, capacity=2)})

    def proof(who, valid=True, avoid_bits=None):
        b = head()
        net = network(b)
        nonce = funds(who, b)["nonce"]
        bits = net["rules"]["admission"]["Pow"]["bits"]
        asset = bytes(base["asset"])
        assert len(asset) < 64
        prefix = (
            b"silt-native/miner-admission/v1\0"
            + bytes.fromhex(genesis.removeprefix("0x"))
            + bytes([len(asset) << 2])
            + asset
            + bytes(key(who))
            + net["version"].to_bytes(4, "little")
            + nonce.to_bytes(8, "little")
        )
        for solution in range(2**20):
            digest = int.from_bytes(
                hashlib.sha384(prefix + solution.to_bytes(8, "little")).digest()[:4], "big"
            )
            if (digest < 1 << (32 - bits)) == valid and (
                avoid_bits is None or digest >= 1 << (32 - avoid_bits)
            ):
                return solution
        raise TimeoutError("bounded fixture proof")

    def claim(who, solution, cold=None):
        return signed(
            who,
            "RegisterUid",
            dict(
                id=base["asset"],
                version=network(head())["version"],
                proof_nonce=solution,
                coldkey=key(cold) if cold else None,
                max_admission=0,
            ),
        )

    worker = "worker/default"

    def invite(label):
        tx(
            label,
            "worker",
            ["subnet", "prepare-hotkey", "PARITY", wallets[worker]["address"]],
            lambda h, b: network(b)["version"],
        )

    invite("invite-work-key")
    solution = proof(worker, avoid_bits=10)
    packet = claim(worker, solution, "worker")
    change = gate("raise-work", {"Pow": dict(bits=10, capacity=2)})
    failed = publish("pow-rule-changed", packet, worker)
    assert packet["height"] < change["height"] < failed["height"]
    check_failed(failed, "current epoch subnet version required")
    invite("refresh-work-key-invitation")
    check_failed(
        publish("wrong-pow", claim(worker, proof(worker, False), "worker"), worker),
        "insufficient admission work",
    )
    solution = proof(worker)
    tx(
        "pow-register",
        worker,
        [
            "subnet",
            "claim-uid",
            "PARITY",
            "--proof-nonce",
            str(solution),
            "--coldkey",
            wallets["worker"]["address"],
        ],
        lambda h, b: compare_success(worker, worker, h, b, 0, "worker"),
    )
    row = publish("capacity-full", claim("extra", proof("extra")), "extra")
    assert row["dispatchError"]
    check_failed(row, "full")
