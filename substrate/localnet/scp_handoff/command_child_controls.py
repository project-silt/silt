"""Exercise pending allocation, child take and validator commission on private SCP."""

import time


def exercise(cli, tx, query, rpc, rows, record, base, n, owner, hot, address, refused):
    def head():
        return rpc("chain_getFinalizedHead")

    def height(b):
        return int(rpc("chain_getHeader", b)["number"], 16)

    def epoch(b):
        return query({"SubnetEpoch": base}, b)

    def neurons(b):
        return query({"Neurons": base}, b)

    child = cli("child", "wallet", "create", "--unencrypted")
    child_hot = cli("child/default", "wallet", "show")
    child_id = list(bytes.fromhex(child["account"]))
    parent_id = list(bytes.fromhex(owner["account"]))
    tx(
        "fund-child",
        "funder",
        ["wallet", "transfer", "--dest", child["address"], "--amount", "0.5"],
        lambda h, b: query({"Account": {"account": child_id}}, b)["free"],
    )
    seats = tx(
        "register-child", "child", ["subnet", "register", "--netuid", str(n)], lambda h, b: neurons(b)
    )

    def seat(wallet):
        return next(r["account"] for r in seats if r["hotkey"] == list(bytes.fromhex(wallet["account"])))

    parent, worker = seat(hot), seat(child_hot)

    def family(who, b):
        return query({"ChildKeys": dict(base, operator=who)}, b)

    def terms(b):
        page = query({"SubnetValidators": dict(base, after=None, limit=16)}, b)
        return next(
            (
                {"take": v["take"], "lastTakeChange": v["last_take_change"]}
                for k, v in page["entries"]
                if k == worker
            ),
            None,
        )

    def state(b):
        return dict(parent=family(parent, b), child=family(worker, b), commission=terms(b))

    def write(label, who, args):
        return tx(
            label,
            who,
            ["subnet", *args],
            lambda h, b: dict(before=state(rpc("chain_getHeader", b)["parentHash"]), after=state(b)),
        )

    def deny(label, who, args, reason):
        refused(label, who, parent_id if who == "owner" else child_id, ["subnet", *args], state, reason)

    def allocation(*percentages):
        return [
            "set-children",
            "PARITY",
            hot["address"],
            *[child_hot["address"] + "=" + p for p in percentages],
        ]

    def take(p):
        return ["child-take", "PARITY", child_hot["address"], p]

    def commission(p):
        return ["hotkey-commission", "PARITY", address(worker), p]

    deny("six-children", "owner", allocation(*(["1"] * 6)), "at most five")
    deny(
        "self-delegation",
        "owner",
        ["set-children", "PARITY", hot["address"], hot["address"] + "=1"],
        "invalid child hotkey",
    )
    # Reserve enough of one earning window for all the independently finalized calls.
    deadline = time.monotonic() + 250
    while time.monotonic() < deadline:
        b = head()
        e = epoch(b)
        target = e["through"] + e["config"]["tempo"]
        if 64 <= target - height(b) <= e["config"]["tempo"]:
            break
        time.sleep(0.6)
    else:
        raise TimeoutError("opening of private child allocation window")
    first = write("allocate-60", "owner", allocation("60"))["after"]
    assert not first["parent"]["active"]["children"]
    assert first["parent"]["pending"]["children"] == [[(2**64 - 1) * 60 // 100, worker]]
    deny("foreign-allocation", "child", allocation("75"), "custody signature required")
    deny("duplicate-allocation", "owner", allocation("25", "25"), "duplicate")
    deny("overallocated", "owner", allocation("60", "50"), "totaling at most 100")
    deny("foreign-child-take", "owner", take("10"), "custody signature required")
    raised = write("child-take-100", "child", take("100"))["after"]
    assert raised["child"]["active"]["take"] == 0 and raised["child"]["pending"]["take"] == 65535
    lower = write("child-take-decrease", "child", take("0"))["after"]
    assert lower["child"]["pending"]["take"] == 0
    up = write("child-take-increase", "child", take("10"))["after"]
    assert up["child"]["pending"]["take"] == 6553
    changed = write("replace-25", "owner", allocation("25"))["after"]
    wanted = [[(2**64 - 1) // 4, worker]]
    assert (
        changed["parent"]["pending"]["children"] == wanted and changed["parent"]["active"]["children"] == []
    )
    assert changed["child"]["pending"]["take"] == 6553
    deny("foreign-commission", "owner", commission("10"), "linked operator coldkey required")
    deny("high-commission", "child", commission("18.01"), "commission exceeds")
    for label, percent, expected in (("commission-ceiling", "18", 11796), ("commission-lowered", "0", 0)):
        changed = write(label, "child", commission(percent))["after"]
        assert (
            changed["commission"]["take"] == expected and changed["parent"]["pending"]["children"] == wanted
        )
    deny("early-commission-increase", "child", commission("1"), "increase is rate limited")
    deadline = time.monotonic() + 300
    while time.monotonic() < deadline:
        last = head()
        if family(parent, last)["active"]["children"] == wanted:
            break
        time.sleep(0.6)
    else:
        raise TimeoutError(
            ("waiting for effective child list", target, height(last), state(last), epoch(last)["through"])
        )
    lo, hi = rows["replace-25"]["height"], height(last)
    while lo < hi:
        mid = (lo + hi) // 2
        if family(parent, rpc("chain_getBlockHash", mid))["active"]["children"] == wanted:
            hi = mid
        else:
            lo = mid + 1
    block = rpc("chain_getBlockHash", lo)
    old, new = state(rpc("chain_getHeader", block)["parentHash"]), state(block)
    shown = cli("owner", "subnet", "children", "PARITY", hot["address"])
    rows["allocation-effective"] = dict(
        height=lo, hash=block, estimatedClose=target, before=old, after=new, cliRead=shown
    )
    record()
