"""Upstream halves of v42's grouped subnet-owner command comparisons."""

import json


def settings(ref, tx, rows, write):
    n = ["--netuid", str(ref.n)]
    # This local root only opens the test ranges. These transactions never count as pairs.
    for label, name, values in [
        ("min-seats", "min_allowed_uids", {"netuid": ref.n, "min_allowed_uids": 0}),
        ("max-mechanisms", "max_mechanism_count", {"max_mechanism_count": 2}),
    ]:
        result = ref.config(label, "sudo_set_" + name, **values)
        ref.on_chain(result)

    def run(label, words, check):
        try:
            tx(label, words, check)
        except (ValueError, RuntimeError, AssertionError, KeyError) as error:
            rows[label] = dict(command=words, error=str(error)[:1300])
            write()

    def verify(field, want):
        def check(h):
            before, after = [ref.read(field, ref.n, at=i) for i in (h - 1, h)]
            expected = want
            if isinstance(want, str) and isinstance(after, dict) and want in after:
                expected = after
            if isinstance(after, tuple) and isinstance(want, list):
                after = list(after)
            assert after == expected, (field, before, after, expected)
            return dict(field=field, before=before, after=after)

        return check

    def raw(method, field, value, args):
        privileged = method in {
            "weights_set_rate_limit",
            "max_allowed_validators",
            "min_non_immune_uids",
        }
        words = [
            "call",
            "AdminUtils.sudo_set_" + method,
            "--args",
            json.dumps(dict(netuid=ref.n, **args)),
            "--signer",
            "coldkey",
            *(["--sudo"] if privileged else []),
            "--no-mev-shield",
        ]
        return words, verify(field, value)

    for label, name, field, value in [
        ("roster-immunity_period", "immunity_period", "ImmunityPeriod", 12),
        (
            "roster-owner_immune_neuron_limit",
            "owner_immune_neuron_limit",
            "ImmuneOwnerUidsLimit",
            2,
        ),
    ]:
        run(
            label,
            ["sudo", "set", *n, "--name", name, "--value", str(value)],
            verify(field, value),
        )
    for label, method, field, value, args in [
        (
            "grade-cooldown",
            "weights_set_rate_limit",
            "WeightsSetRateLimit",
            4,
            {"weights_set_rate_limit": 4},
        ),
        (
            "commit-enabled",
            "commit_reveal_weights_enabled",
            "CommitRevealWeightsEnabled",
            False,
            {"enabled": False},
        ),
        (
            "mode-max_allowed_validators",
            "max_allowed_validators",
            "MaxAllowedValidators",
            1,
            {"max_allowed_validators": 1},
        ),
        (
            "roster-min_non_immune_uids",
            "min_non_immune_uids",
            "MinNonImmuneUids",
            2,
            {"min": 2},
        ),
        (
            "mode-liquid_alpha_enabled",
            "liquid_alpha_enabled",
            "LiquidAlphaOn",
            True,
            {"enabled": True},
        ),
        (
            "mode-alpha_values",
            "alpha_values",
            "AlphaValues",
            [15000, 55000],
            {"alpha_low": 15000, "alpha_high": 55000},
        ),
        (
            "mode-liquid_alpha_consensus_mode",
            "liquid_alpha_consensus_mode",
            "LiquidAlphaConsensusMode",
            "Previous",
            {"mode": "Previous"},
        ),
    ]:
        run(label, *raw(method, field, value, args))
    run(
        "mode-epoch_consensus",
        ["sudo", "set", *n, "--name", "epoch_consensus", "--value", "Null"],
        verify("SubnetEpochConsensus", "Null"),
    )
    words = ["sudo", "set", *n, "--name", "epoch_consensus", "--value", "Yuma"]
    follow_up = ref.command("owner", *words, ok=None)
    height = ref.on_chain(follow_up)
    before, after = [
        ref.read("SubnetEpochConsensus", ref.n, at=h) for h in (height - 1, height)
    ]
    assert before == "Null"
    if follow_up["success"]:
        assert after == "Yuma"
    else:
        assert (
            follow_up["error"]["name"] == "TxRateLimitExceeded" and after == "Null"
        ), follow_up
    rows["immediate-mode-change"] = dict(
        command=words,
        height=height,
        hash=follow_up["block_hash"],
        transaction=follow_up,
        state={"before": before, "after": after},
    )
    write()
    run(
        "mode-alpha_sigmoid_steepness",
        ["sudo", "set", *n, "--name", "alpha_sigmoid_steepness", "--value", "9"],
        verify("AlphaSigmoidSteepness", 9),
    )
    run(
        "roster-max_allowed_uids",
        ["sudo", "set", *n, "--name", "max_allowed_uids", "--value", "64"],
        verify("MaxAllowedUids", 64),
    )
    run(
        "mechanisms-mechanism_count",
        ["sudo", "mechanisms", "count", *n, "--value", "2"],
        verify("MechanismCountCurrent", 2),
    )
    run(
        "mechanisms-mechanism_emission_split",
        *raw(
            "mechanism_emission_split",
            "MechanismEmissionSplit",
            [32768, 32767],
            {"maybe_split": [32768, 32767]},
        ),
    )
    who = ref.hot("validator")
    run(
        "sn_owner_hotkey",
        *raw("sn_owner_hotkey", "SubnetOwnerHotkey", who, {"hotkey": who}),
    )
    refused = ref.command(
        "owner", "sudo", "set", *n, "--name", "tempo", "--value", "4", ok=False
    )
    assert "360" in str(refused) and "50400" in str(refused), refused
    rows["short-tempo"] = dict(
        command=["sudo", "set", *n, "--name", "tempo", "--value", "4"], refusal=refused
    )
    write()
    run(
        "mode-tempo",
        ["sudo", "set", *n, "--name", "tempo", "--value", "361"],
        verify("Tempo", 361),
    )
