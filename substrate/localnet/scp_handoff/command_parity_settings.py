"""Verify owner settings after their effective epoch on the private four-operator chain."""

import time


def exercise_settings(cli, tx, query, rpc, base, n, designated, rows, record):
    net = ["--netuid", str(n)]

    def state(name, block):
        return query({name: base}, block)

    def settled(probe):
        deadline = time.monotonic() + 150
        while time.monotonic() < deadline:
            block = rpc("chain_getFinalizedHead")
            value = probe(block)
            if value is not None:
                return {"block": block, "value": value}
            time.sleep(0.8)
        raise TimeoutError("scheduled value did not take effect")

    def action(label, words, check):
        try:
            return tx(label, "owner", words, check)
        except (
            RuntimeError,
            KeyError,
            ValueError,
            AssertionError,
            TimeoutError,
        ) as error:
            rows[label] = dict(command=words, error=str(error)[:1000])
            record()

    def policy(h, b):
        value = state("RosterPolicy", b)
        assert value == {
            "capacity": 64,
            "replacement": {
                "immunity_blocks": 12,
                "owner_protected": 2,
                "min_nonimmune": 2,
            },
        }, value
        return value

    action(
        "roster",
        [
            "subnet",
            "set-roster-policy",
            *net,
            "--capacity",
            "64",
            "--when-full",
            "replace",
            "--immunity-blocks",
            "12",
            "--protect-owner-uids",
            "2",
            "--min-nonimmune",
            "2",
        ],
        policy,
    )

    def cooldown(h, b):
        def probe(at):
            value = state("GradePolicy", at)["active"]
            return value if value["weights_rate_limit"] == 4 else None

        return settled(probe)

    action(
        "grade-cooldown",
        [
            "subnet",
            "schedule-grade-policy",
            *net,
            "--min-allowed-weights",
            "2",
            "--max-weights-limit",
            "65535",
            "--weights-rate-limit",
            "4",
        ],
        cooldown,
    )

    def cleared(h, b):
        def probe(at):
            score = cli("owner", "sudo", "get", *net, "--name", "commit_reveal_period")
            return score if score["parameters"]["commit_reveal_period"] == 0 else None

        return settled(probe)

    action(
        "commit-enabled",
        ["subnet", "schedule-commit-reveal", *net, "--period", "0"],
        cleared,
    )

    def config(mode, tempo, permits):
        def check(h, b):
            def probe(at):
                cfg = state("SubnetEpoch", at)["config"]
                return (
                    cfg
                    if (cfg["mode"], cfg["tempo"], cfg["permits"])
                    == (mode, tempo, permits)
                    else None
                )

            return settled(probe)

        return check

    action(
        "mode-null",
        ["subnet", "mode", *net, "--mode", "Null", "--tempo", "4", "--permits", "1"],
        config("Null", 4, 1),
    )
    liquid = {"low": 15000, "high": 55000, "steepness": 9, "consensus": "Previous"}
    action(
        "mode-liquid",
        [
            "subnet",
            "mode",
            *net,
            "--mode",
            "YumaLiquid",
            "--alpha-low",
            "15000",
            "--alpha-high",
            "55000",
            "--steepness",
            "9",
            "--consensus-source",
            "Previous",
        ],
        config({"YumaLiquid": liquid}, 4, 1),
    )

    def mechanisms(h, b):
        def probe(at):
            s = state("Mechanisms", at)
            return s if s["split"] == [32768, 32767] else None

        return settled(probe)

    action("mechanisms", ["subnet", "set-mechanisms", *net, "50,50"], mechanisms)

    def designated_key(h, b):
        data = query({"SubnetOwnerHotkey": {"netuid": n}}, b)
        assert bytes(data["hotkey"]).hex() == designated["account"]
        return data

    action(
        "sn_owner_hotkey",
        [
            "sudo",
            "set",
            *net,
            "--name",
            "sn_owner_hotkey",
            "--value",
            designated["address"],
        ],
        designated_key,
    )

    # The upstream CLI accepts tempos from 360. Schedule the shared value last,
    # after the short local epochs used to bring the other settings into effect.
    action(
        "mode-tempo",
        ["subnet", "mode", *net, "--mode", "Yuma", "--tempo", "361", "--permits", "1"],
        config("Yuma", 361, 1),
    )
