"""Real ML-DSA CLI submissions to an authenticated RPC on the private v42 SCP fixture."""

import json
import re
import time


def exercise(
    cli, tx, query, rpc, rows, record, home, base, n, owner, hot, owner_id, hot_id, account, address, section, recover=None
):
    net = ["--netuid", str(n)]

    def head():
        return rpc("chain_getFinalizedHead")

    def state(name, block=None):
        return query({name: base}, block or head())

    def wait(read, ready, label, seconds=360):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            value = read()
            if ready(value):
                return value
            time.sleep(0.5)
        raise TimeoutError(label)

    def funds(actor, block):
        return query({"Account": {"account": actor}}, block)

    def refused(label, who, actor, words, probe, reason):
        old = head()
        before = probe(old)
        try:
            cli(who, *words, "--yes")
        except RuntimeError as exc:
            message = str(exc).strip()
            if not re.search(reason, message, re.I):
                raise
        else:
            raise AssertionError("expected a refusal for " + label)
        included = re.search(r"charged dispatch failure at (0x[0-9a-f]{64})", message)
        block = included[1] if included else head()
        prior = rpc("chain_getHeader", block)["parentHash"] if included else old
        after = probe(block)
        prior_account, last_account = funds(actor, prior), funds(actor, block)
        delta = last_account["nonce"] - prior_account["nonce"]
        assert before == after and delta == int(bool(included)), (label, before, after, delta)
        row = dict(
            command=words,
            signer=who,
            reason=message,
            before=before,
            after=after,
            nonceDelta=delta,
            observedAt=block,
            feeGrains=prior_account["free"] - last_account["free"],
        )
        if included:
            row.update(height=int(rpc("chain_getHeader", block)["number"], 16), hash=block)
        rows[label] = row
        record()
        print(label, flush=True)

    if section == "final-controls":
        from command_final_controls import exercise as final_controls
        return final_controls(cli, tx, query, rpc, rows, record, base, n, owner, hot, address, refused, wait)

    if section == "child-controls":
        from command_child_controls import exercise as child_controls
        return child_controls(cli, tx, query, rpc, rows, record, base, n, owner, hot, address, refused)

    if section == "handoff":
        return handoff(cli, tx, query, rpc, rows, base, n, owner, owner_id, hot_id, account, address, refused)

    def cfg(block=None):
        return state("SubnetEpoch", block)["config"]

    def settle(expected):
        return wait(cfg, lambda actual: actual == expected, "epoch configuration activation")

    for name, field, value in (
        ("kappa", "kappa", 32001),
        ("activity_cutoff", "activity_cutoff", 350),
        ("bonds_moving_avg", "bonds_moving_average", 810000),
        ("bonds_penalty", "bonds_penalty", 63000),
    ):
        old = cfg()
        expected = {**old, field: value}

        def check(h, b):
            v = state("SubnetEpoch", b)
            assert (v["pending"]["config"] if v["pending"] else v["config"]) == expected
            return dict(before=old, effective=settle(expected))

        tx(name, "owner", ["sudo", "set", *net, "--name", name, "--value", str(value)], check)
    refused(
        "invalid-cutoff",
        "owner",
        owner_id,
        ["sudo", "set", *net, "--name", "activity_cutoff", "--value", "1"],
        cfg,
        "must be between",
    )
    refused(
        "wrong-setter-owner",
        "owner/default",
        hot_id,
        ["sudo", "set", *net, "--name", "kappa", "--value", "127"],
        cfg,
        "only the subnet owner",
    )

    def weights(b):
        return state("SubnetEpoch", b)["members"][0]["weights"]

    def checked_weights(h, b):
        value = weights(b)
        assert value == [[0, 65535]], value
        return value

    tx("set-first", "owner/default", ["subnet", "weights", "PARITY", "0=11"], checked_weights)
    refused(
        "set-invalid",
        "owner/default",
        hot_id,
        ["subnet", "weights", "PARITY", "60000=22"],
        weights,
        "target|uid|roster",
    )
    tx("set-after-failure", "owner/default", ["subnet", "weights", "PARITY", "0=33"], checked_weights)
    tx(
        "enable-manual",
        "owner",
        ["sudo", "set", *net, "--name", "commit_reveal_period", "--value", "1"],
        lambda h, b: wait(
            lambda: cli("owner", "sudo", "get", *net, "--name", "commit_reveal_period"),
            lambda v: v["parameters"]["commit_reveal_period"] == 1,
            "manual grade enablement",
        ),
    )
    old = cfg()
    tx(
        "grading-tempo",
        "owner",
        ["subnet", "mode", "PARITY", "--mode", "Yuma", "--tempo", "28"],
        lambda h, b: settle({**old, "tempo": 28}),
    )
    for i in (1, 2, 3):
        (home / "scores.json").write_text(json.dumps({"uids": [0], "weights": [11 * i], "version_key": 0}))
        cli(
            "owner/default",
            "subnet",
            "prepare-reveal",
            "--scores-file",
            "/home/scores.json",
            "--output",
            f"/home/grade{i}.json",
        )

    def queue(b):
        return query({"WeightCommitments": dict(base, validator=hot_id)}, b)["commits"]

    def recent():
        b = head()
        return int(rpc("chain_getHeader", b)["number"], 16) - state("SubnetEpoch", b)["through"]

    wait(recent, lambda age: 0 <= age <= 4, "early grading epoch")

    def grade(verb, idx):
        return ["subnet", verb + "-weights", "PARITY", "--reveal-file", f"/home/grade{idx}.json"]

    tx("commit-first", "owner/default", grade("commit", 1), lambda h, b: queue(b))
    refused(
        "commit-invalid",
        "owner/default",
        hot_id,
        ["subnet", "commit-weights", "--netuid", "65000", "--reveal-file", "/home/grade2.json"],
        queue,
        "unknown|registered|netuid|subnet",
    )
    tx("commit-after-failure", "owner/default", grade("commit", 2), lambda h, b: queue(b))
    commits = queue(head())
    assert len(commits) == 2 and commits[0]["epoch"] == commits[1]["epoch"], commits

    if recover:
        recover(queue, commits)

    def epoch():
        return cli("owner/default", "subnet", "weight-commitments", "PARITY", "--validator", hot["address"])[
            "policy"
        ]["epoch"]

    wait(epoch, lambda number: number == commits[0]["epoch"] + 1, "reveal window")
    first = tx(
        "reveal-first",
        "owner/default",
        grade("reveal", 1),
        lambda h, b: dict(weights=weights(b), queue=queue(b)),
    )
    assert len(first["queue"]) == 1 and first["queue"][0]["hash"] == commits[1]["hash"]
    refused(
        "reveal-bad-second",
        "owner/default",
        hot_id,
        grade("reveal", 3),
        queue,
        "no finalized commitment matches",
    )
    assert not tx("reveal-corrected", "owner/default", grade("reveal", 2), lambda h, b: queue(b))
    if not recover:
        handoff(cli, tx, query, rpc, rows, base, n, owner, owner_id, hot_id, account, address, refused)


def handoff(cli, tx, query, rpc, rows, base, n, owner, owner_id, hot_id, account, address, refused):
    successor = cli("successor", "wallet", "create", "--unencrypted")["address"]
    new_id = account(successor)
    reference = ["PARITY"]
    old_address = owner["address"]

    def custody(block):
        net = query({"Subnet": base}, block)["subnet"]
        return dict(
            owner=net["owner"],
            version=net["version"],
            offer=query({"CustodyOffer": dict(base, role="SubnetOwner")}, block),
        )

    offer = ["subnet", "offer-custody", *reference, "--to", successor]
    accept = ["subnet", "accept-custody", *reference, "--from", old_address]

    def receipt(h, b):
        return custody(b)

    tx(
        "fund-successor",
        "funder",
        ["wallet", "transfer", "--dest", successor, "--amount", "0.2"],
        lambda h, b: query({"Account": {"account": new_id}}, b)["free"],
    )
    first = tx("custody-offer", "owner", offer, receipt)
    assert first["owner"] == owner_id and first["offer"]["to"] == new_id
    refused("wrong-successor", "owner/default", hot_id, accept, custody, "no matching handover")
    cancelled = tx("custody-cancel", "owner", ["subnet", "cancel-custody", *reference], receipt)
    assert cancelled["offer"] is None and cancelled["owner"] == owner_id
    refused("accept-after-cancel", "successor", new_id, accept, custody, "no matching handover")
    tx("custody-reoffer", "owner", offer, receipt)
    changed = tx(
        "policy-change",
        "owner",
        ["subnet", "set-roster-policy", *reference, "--capacity", "2", "--when-full", "wait"],
        receipt,
    )
    assert changed["owner"] == owner_id and changed["version"] != changed["offer"]["policy_version"]
    refused("accept-stale-offer", "successor", new_id, accept, custody, "no matching handover")
    renewed = tx("refresh-offer", "owner", offer, receipt)
    assert renewed["version"] == renewed["offer"]["policy_version"]

    def transfer_role(h, b):
        parent = rpc("chain_getHeader", b)["parentHash"]

        def snapshot(at):
            return dict(
                **custody(at),
                previousFree=query({"Account": {"account": owner_id}}, at)["free"],
                successorFree=query({"Account": {"account": new_id}}, at)["free"],
            )

        old, new = snapshot(parent), snapshot(b)
        assert old["owner"] == owner_id and new["owner"] == new_id and new["offer"] is None
        assert old["previousFree"] == new["previousFree"] and new["previousFree"] > 0
        return dict(before=old, after=new)

    moved = tx("accept-current-offer", "successor", accept, transfer_role)
    assert (
        moved["before"]["successorFree"] - moved["after"]["successorFree"]
        == rows["accept-current-offer"]["feeGrains"]
    )
    refused("duplicate-accept", "successor", new_id, accept, custody, "no matching handover")

    # Changing one role leaves the other controller and the stable UID intact.
    def linked(block):
        neurons = query({"Neurons": base}, block)
        return [
            dict(uid=row["uid"], account=row["account"], coldkey=row["coldkey"], hotkey=row["hotkey"])
            for row in neurons
        ]

    prior = next(row for row in linked(rpc("chain_getFinalizedHead")) if row["hotkey"] == hot_id)
    assert prior["coldkey"] == owner_id and prior["uid"] == 0
    operator = prior["account"]
    stable_address = address(operator)
    role = dict(base, role={"Operator": operator})

    def op_state(block):
        return dict(
            subnetOwner=custody(block)["owner"],
            offer=query({"CustodyOffer": role}, block),
            active=next((r for r in linked(block) if r["account"] == operator), None),
        )

    def op_read(h, b):
        return op_state(b)

    flags = ["--operator", stable_address]
    offered = tx("operator-offer", "owner", [*offer, *flags], op_read)
    assert offered["active"] == prior and offered["offer"]["to"] == new_id
    refused(
        "operator-wrong-successor",
        "owner/default",
        hot_id,
        [*accept, *flags],
        op_state,
        "no matching handover",
    )
    changed = tx("operator-accept", "successor", [*accept, *flags], op_read)
    assert changed == dict(subnetOwner=new_id, offer=None, active=None)
    replacement = cli("successor/default", "wallet", "show")["address"]
    replacement_id = account(replacement)
    tx(
        "fund-successor-hot",
        "funder",
        ["wallet", "transfer", "--dest", replacement, "--amount", "0.1"],
        lambda h, b: query({"Account": {"account": replacement_id}}, b)["free"],
    )
    prepared = tx(
        "operator-propose-work-key",
        "successor",
        ["subnet", "prepare-hotkey", *reference, replacement, *flags],
        op_read,
    )
    assert prepared["active"] is None
    restored = tx(
        "operator-activate-work-key",
        "successor/default",
        ["subnet", "accept-hotkey", *reference, successor],
        op_read,
    )
    assert restored["active"] == dict(
        uid=prior["uid"], account=operator, hotkey=replacement_id, coldkey=new_id
    )
    setting = ["sudo", "set", "--netuid", str(n), "--name", "kappa", "--value", "33001"]
    refused("old-owner-cannot-configure", "owner", owner_id, setting, custody, "only the subnet owner")

    def updated(h, b):
        epoch = query({"SubnetEpoch": base}, b)
        cfg = (epoch["pending"] or epoch)["config"]
        assert cfg["kappa"] == 33001
        return dict(owner=custody(b)["owner"], kappa=cfg["kappa"])

    tx("successor-configures", "successor", setting, updated)
