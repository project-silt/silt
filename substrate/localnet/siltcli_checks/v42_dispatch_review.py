"""Disposition of the private local499 calls previously missing from the v41 index."""

from collections import Counter, defaultdict
import json
from parity_catalog import BASE, dispatch, lines, load, silt_variants, write


# A pallet-wide entry is valid only when the whole dispatch facility is absent.
FACILITIES = {
    "Utility": "No generic dispatch-as, derivative account or multi-call executor.",
    "Sudo": "Release stewards can authorize specific upgrades and rotations. They cannot dispatch arbitrary root calls or impersonate users.",
    "Multisig": "No general multisignature account, pending approval or deposit lifecycle. SCP quorum signatures certify blocks.",
    "Preimage": "No general runtime preimage registry or deposit.",
    "Scheduler": "No arbitrary scheduled FRAME calls or retry agenda. Silt schedules specific changes inside their owning features.",
    "Proxy": "No general account proxy or announcement registry. Fee grants and delegated grading authorize narrower operations.",
    "Commitments": "No equivalent generic commitment storage. Silt grade commitments bind a particular score submission.",
    "SafeMode": "No matching safe-mode entry, extension, deposit or forced-exit facility.",
    "Crowdloan": "No crowdloan campaign, contribution or refund state machine.",
    "Swap": "Silt trades against funded order-book offers. It has no concentrated-liquidity pool or LP positions.",
    "Contracts": "No general user-deployed contracts VM. Silt service escrow has a fixed set of actions.",
    "MevShield": "No Bittensor encrypted-extrinsic queue or rotating shield. PQ transport authenticates the endpoint and protects the connection.",
    "LimitOrders": "Bittensor's authorized order executor and linked outputs have no matching dispatch on Silt's funded order book.",
    "HashedAccounts": "No matching hashed-account descriptor registration, deposit or protected derivative registry.",
}


# Only listed calls inherit a reviewed rule. A new or missed upstream call must fail generation.
def review():
    table = {}

    def add(pallet, names, status, reason, targets=(), cmds=(), labels=(), bt=()):
        for n in names.split():
            key = pallet + "." + n
            if key in table:
                raise ValueError("duplicate review " + key)
            table[key] = dict(
                disposition=status,
                detail=reason,
                siltTargets=list(targets),
                siltCommands=list(cmds),
                btcliCommands=list(bt),
                scenarios=list(labels),
            )

    def admin(names, *args):
        add("AdminUtils", " ".join("sudo_set_" + n for n in names.split()), *args)

    def subnet(names, *args):
        add("SubtensorModule", names, *args)

    add(
        "Timestamp",
        "set",
        "consensus difference",
        "Block construction supplies slot time. Silt exposes no user timestamp setter.",
        ("SiltTransactions.begin_scp_pages",),
    )
    add(
        "Grandpa",
        "report_equivocation report_equivocation_unsigned note_stalled",
        "SCP difference",
        "Silt finalizes post-handoff blocks with SCP certificates. It has no GRANDPA voter or GRANDPA misbehavior-report extrinsic.",
    )
    add(
        "AdminUtils",
        "swap_authorities schedule_grandpa_change",
        "SCP difference",
        "Silt uses founding and successor SCP quorums with ML-DSA keys and certified transitions. These authority-management calls cannot select the Silt quorum.",
    )
    add(
        "Drand",
        "write_pulse set_beacon_config set_oldest_stored_round",
        "quantum-resistance difference",
        "Private Silt v42 accepts no new drand timed grades and exposes no live drand administration pallet. Historical settlement has separate rules.",
    )
    subnet(
        "commit_timelocked_mechanism_weights_for",
        "quantum-resistance difference",
        "The legacy delegated timed-grade variant is rejected for new submissions. Manual salted commitments and reveals remain separate.",
        ("EpochCall.CommitTimedMechanismWeightsFor",),
    )
    subnet(
        "associate_evm_key",
        "quantum-resistance difference",
        "No EVM account association authenticated by a classical EVM signature.",
    )
    add(
        "AdminUtils",
        "sudo_set_evm_chain_id sudo_toggle_evm_precompile",
        "absent facility",
        "No corresponding EVM runtime. The absence of an EVM is broader than the choice of wallet signature.",
    )
    add(
        "Balances",
        "transfer_keep_alive",
        "workflow counterpart",
        "A funded wallet pays a named recipient. Silt charges a fixed fee and does not expose FRAME's keep-alive switch.",
        ("Action.Transfer",),
        ("wallet transfer",),
        ("transfer",),
        ("wallet transfer",),
    )
    add(
        "Balances",
        "transfer_allow_death transfer_all",
        "partial semantics",
        "Silt can transfer an explicit amount. Account reaping, keep-alive flags and the native sweep operation have no matching CLI mode.",
        ("Action.Transfer",),
    )
    add(
        "Balances",
        "force_transfer force_unreserve upgrade_accounts force_set_balance force_adjust_total_issuance burn",
        "absent facility",
        "Silt's native transfer and subnet registration burn provide no matching FRAME balance maintenance, forced balance change or voluntary native burn call.",
    )
    for n, target in (
        ("batch_set_weights", "SetWeights"),
        ("batch_commit_weights", "CommitWeights"),
        ("batch_reveal_weights", "RevealWeights"),
    ):
        subnet(
            n,
            "partial semantics",
            "Silt has a single grade operation. Repeating it changes fees, failure boundaries and inclusion guarantees.",
            ("EpochCall." + target,),
        )
    subnet(
        "serve_axon_tls",
        "workflow counterpart",
        "Both hotkeys publish endpoints. Silt requires a commitment binding the worker CA, genesis, UID and endpoint. The stock compact certificate alone is rejected. This exercise verifies publication.",
        ("EpochCall.ServeAxonTls",),
        ("axon set", "tx serve-axon-tls"),
        ("axon-tls", "axon-tls-tx"),
        ("axon set", "tx serve-axon-tls"),
    )
    subnet(
        "serve_prometheus",
        "workflow counterpart",
        "Registered hotkey publishes its metrics endpoint.",
        ("EpochCall.ServePrometheus",),
        ("tx serve-prometheus",),
        ("prometheus",),
        ("tx serve-prometheus",),
    )
    subnet(
        "set_subnet_identity",
        "workflow counterpart",
        "Owner patches identity through sudo or replaces its fields through tx.",
        ("SubnetCall.SetSubnetIdentity",),
        ("sudo set-identity", "tx set-subnet-identity"),
        ("identity-edit", "identity-replace"),
        ("sudo set-identity", "tx set-subnet-identity"),
    )
    subnet(
        "root_register claim_root sudo_set_root_claim_threshold",
        "absent facility",
        "No Bittensor root-network enrollment or root-dividend claim facility. Subnet grading and SCP attendance use different roles.",
    )
    subnet(
        "sudo_set_tx_childkey_take_rate_limit sudo_set_min_childkey_take sudo_set_max_childkey_take set_pending_childkey_cooldown set_auto_parent_delegation_enabled",
        "partial semantics",
        "Silt supports child relationships and individual child take. This upstream policy control has no corresponding setter.",
        ("EpochCall.SetChildren", "EpochCall.SetChildTake"),
    )
    subnet(
        "faucet", "absent facility", "No dispatchable native faucet in the v42 runtime."
    )
    subnet(
        "dissolve_network root_dissolve_network register_leased_network terminate_lease update_symbol",
        "absent facility",
        "Subnet registration and owner transfer do not implement dissolution, leasing or changing an existing token symbol.",
    )
    subnet(
        "set_identity",
        "absent facility",
        "Silt stores subnet identity. It has no corresponding on-chain account profile.",
    )
    subnet(
        "swap_stake stake_into_basket swap_basket swap_basket_many",
        "absent facility",
        "No atomic cross-subnet pool conversion or stake basket. Same-subnet delegation switch has different economics.",
    )
    subnet(
        "recycle_alpha burn_alpha add_stake_burn",
        "absent facility",
        "No corresponding alpha recycle, voluntary burn or pool stake-burn dispatch.",
    )
    subnet(
        "dispute_coldkey_swap reset_coldkey_swap reset_coldkey_swap_keep_locked clear_coldkey_swap_announcement release_own_coldkey_swap_destination_reservation",
        "partial semantics",
        "Silt has a bilateral, role-scoped custody handover. Upstream coldkey-wide dispute, reset and reservation handling are absent.",
        ("Call.Offer", "Call.Accept", "Call.Cancel"),
    )
    subnet(
        "enable_voting_power_tracking disable_voting_power_tracking sudo_set_voting_power_ema_alpha",
        "absent facility",
        "No matching voting-power EMA tracking subsystem.",
    )
    subnet(
        "lock_stake move_lock set_perpetual_lock set_reject_locked_alpha set_reject_staking_hotkey_growth transfer_stake_and_hotkey",
        "absent facility",
        "Silt subnet delegation does not implement the upstream lock, rejection or combined hotkey-and-position transfer.",
    )
    subnet(
        "add_collateral set_min_collateral",
        "absent facility",
        "No matching resource-subnet collateral and stake-drain mechanism.",
    )
    subnet(
        "feed_tao_usd_price mint_gamma mint_gamma_with_stake move_gamma close_gamma_deposit set_gamma_deposit_daily_spend_cap spend_gamma deposit_gamma withdraw_gamma transfer_gamma",
        "absent facility",
        "No gamma issuance, collateralized deposit, oracle or spending ledger.",
    )
    subnet(
        "set_service",
        "absent facility",
        "The upstream dispatch records a service URL for a subnet hotkey. Silt's paid service listings do not update that field.",
    )

    for suffix, target, path, label, note in [
        (
            "serving_rate_limit",
            "EpochCall.SetServingRateLimit",
            "sudo set",
            "serving_rate_limit",
            "Per-subnet interval between endpoint updates.",
        ),
        (
            "weights_version_key",
            "EpochCall.ScheduleWeightsVersion",
            "sudo set",
            "weights_version",
            "Silt schedules the minimum version at a scoring boundary.",
        ),
        (
            "min_allowed_weights",
            "EpochCall.ScheduleGradePolicy",
            "sudo set",
            "min_allowed_weights",
            "Silt schedules a grade-policy record.",
        ),
        (
            "commit_reveal_weights_interval",
            "EpochCall.ScheduleCommitReveal",
            "sudo set",
            "commit_reveal_period",
            "Silt schedules reveal delay in epochs.",
        ),
        (
            "sn_owner_hotkey",
            "SubnetCall.SetSubnetOwnerHotkey",
            "sudo set",
            "sn_owner_hotkey",
            "The designated hotkey and the UID occupant are distinct.",
        ),
    ]:
        admin(
            suffix,
            "workflow counterpart",
            note,
            (target,),
            (path,),
            (label,),
            (("call",) if suffix == "sn_owner_hotkey" else ("sudo set",)),
        )
    admin(
        "weights_set_rate_limit",
        "grouped setting",
        "Silt changes the score cooldown in a versioned grade-policy record; its sudo setter is read-only for this field.",
        ("EpochCall.ScheduleGradePolicy",),
        ("subnet schedule-grade-policy",),
        ("grade-cooldown",),
        ("call",),
    )
    admin(
        "commit_reveal_weights_enabled",
        "grouped setting",
        "Silt uses zero reveal period for public grading and a nonzero period for manual commit/reveal.",
        ("EpochCall.ScheduleCommitReveal",),
        ("subnet schedule-commit-reveal",),
        ("commit-enabled",),
        ("call",),
    )
    for suffix in "immunity_period max_allowed_uids owner_immune_neuron_limit min_non_immune_uids".split():
        admin(
            suffix,
            "grouped setting",
            "Roster capacity and replacement protections are coupled in a Silt owner policy. Authority and UID ceilings can differ.",
            ("EpochCall.SetRosterPolicy",),
            ("subnet set-roster-policy",),
            ("roster-" + suffix,),
            (("call",) if suffix == "min_non_immune_uids" else ("sudo set",)),
        )
    for suffix in "tempo max_allowed_validators epoch_consensus liquid_alpha_enabled alpha_values liquid_alpha_consensus_mode alpha_sigmoid_steepness".split():
        admin(
            suffix,
            "grouped setting",
            "Silt schedules an epoch configuration. Liquid-alpha bounds, steepness and consensus source form one scoring mode.",
            ("EpochCall.ScheduleConfig",),
            ("subnet mode",),
            ("mode-" + suffix,),
            (
                ("sudo set",)
                if suffix in {"tempo", "epoch_consensus", "alpha_sigmoid_steepness"}
                else ("call",)
            ),
        )
    for suffix in "mechanism_count mechanism_emission_split".split():
        admin(
            suffix,
            "grouped setting",
            "Silt sets the mechanism count through the length of a scheduled emission split.",
            ("EpochCall.ScheduleMechanisms",),
            ("subnet set-mechanisms",),
            ("mechanisms-" + suffix,),
            (("sudo mechanisms count",) if suffix == "mechanism_count" else ("call",)),
        )
    admin(
        "kappa activity_cutoff bonds_moving_average bonds_penalty",
        "runtime field only",
        "The versioned epoch configuration carries this field. Stock siltcli exposes the value but lacks an independent matching write option.",
        ("EpochCall.ScheduleConfig",),
    )
    admin(
        "network_pow_registration_allowed network_registration_allowed min_difficulty max_difficulty difficulty target_registrations_per_interval adjustment_interval adjustment_alpha min_burn max_burn max_registrations_per_block",
        "partial semantics",
        "Silt has subnet-specific membership rules, including fee and PoW gates. No matching individual upstream tuning control was identified.",
        ("SubnetCall.Edit",),
    )
    admin(
        "subnet_owner_cut owner_cut_enabled total_issuance",
        "upstream deprecated",
        "The spec-499 upstream implementation always returns Deprecated. Its presence in metadata does not expose a working upstream setter.",
    )
    admin(
        "min_childkey_take_per_subnet default_take tx_delegate_take_rate_limit min_delegate_take",
        "partial semantics",
        "Commission and child take exist for individual relationships. Their upstream governance limits are separate.",
        ("EpochCall.SetChildTake", "EpochCall.SetHotkeyCommission"),
    )
    admin(
        "coldkey_swap_announcement_delay coldkey_swap_reannouncement_delay",
        "partial semantics",
        "No chain-wide coldkey swap announcement timetable in Silt's role-scoped custody protocol.",
        ("Call.Offer",),
    )
    admin(
        "min_allowed_uids max_mechanism_count",
        "partial semantics",
        "The Silt mode determines built-in bounds. The upstream minimum or global maximum has no matching setter.",
    )
    admin(
        "start_call_delay",
        "partial semantics",
        "Silt has an owner start call and a start schedule without this mutable global delay.",
        ("SubnetCall.StartCall",),
    )
    admin(
        "activity_cutoff_factor rho bonds_reset_enabled yuma3_enabled commit_reveal_version max_timelocked_commits_per_hotkey",
        "absent control",
        "No matching independent v42 grading parameter or protocol version switch.",
    )
    admin(
        "tx_rate_limit stake_threshold nominator_min_required_stake subnet_limit network_rate_limit network_immunity_period network_min_lock_cost lock_reduction_interval rao_recycled toggle_transfer recycle_or_burn subtoken_enabled ck_burn admin_freeze_window owner_hparam_rate_limit dissolve_network_schedule_duration",
        "absent control",
        "No matching mutable global or per-subnet administration call in private Silt metadata.",
    )
    admin(
        "subnet_moving_alpha ema_price_halving_period tao_flow_cutoff tao_flow_normalization_exponent emission_bar_quantile emission_bar_rank emission_gate_exponent tao_flow_smoothing_factor net_tao_flow_enabled burn_half_life burn_increase_mult owner_cut_auto_lock_enabled subnet_emission_enabled subnet_emission_weights subnet_emission_weights_v2 subnet_emission_weights_rate_limit max_epochs_per_block",
        "absent control",
        "Silt subnet issuance and score settlement have no corresponding Bittensor economic parameter setter.",
    )
    admin(
        "collateral_lock_share collateral_drain_ratio basket_min_trade_tao basket_concentration_cap basket_trading_enabled basket_trading_frozen basket_daily_turnover_cap basket_liquidity_cap basket_claim_dust basket_trade_max_slippage_bps basket_trade_refill_blocks basket_trade_price_reference",
        "absent facility",
        "No corresponding collateral or basket market on Silt.",
    )
    admin(
        "hashed_accounts_enabled hashed_account_registration_deposit",
        "absent facility",
        "No hashed-account descriptor registration subsystem.",
    )
    admin(
        "tao_usd_price_oracle subnet_gamma_enabled gamma_enabled subnet_gamma_emission_whitelisted",
        "absent facility",
        "No gamma or TAO price oracle subsystem.",
    )
    admin(
        "commit_burn_enabled commit_burn_min commit_burn_max commit_burn_half_life commit_burn_increase_mult",
        "absent control",
        "No corresponding dynamic commitment-burn control.",
    )
    add(
        "AdminUtils",
        "sudo_trim_to_max_allowed_uids sudo_trim_null_uids_batch",
        "partial semantics",
        "Silt will refuse a capacity below occupied UIDs. It has no equivalent bulk pruning action.",
        ("EpochCall.SetRosterPolicy",),
    )
    return table


def silt_case(label):
    if label.startswith("roster-"):
        return "roster"
    if label.startswith("mechanisms-"):
        return "mechanisms"
    if label == "mode-tempo":
        return label
    if label in ("mode-epoch_consensus", "mode-max_allowed_validators"):
        return "mode-null"
    if label.startswith("mode-"):
        return "mode-liquid"
    return label


def compare_state(label, silt, upstream):
    """Normalize the specific outcome exercised, retaining original values in both receipts."""
    s, b = silt["state"], upstream["state"]
    if label == "transfer":
        left, right = s["recipientIncrease"], b["recipientIncrease"]
    elif label in ("identity-edit", "identity-replace"):
        left, right = s, b
    elif label in ("axon-tls", "axon-tls-tx", "prometheus"):
        import ipaddress

        for record, ip in (
            (silt, int.from_bytes(bytes(s[1]["ip"]), "big")),
            (upstream, b["ip"]),
        ):
            assert ip == int(
                ipaddress.ip_address(
                    record["command"][record["command"].index("--ip") + 1]
                )
            )
        left, right = ([x["port"], x["ip_type"]] for x in (s[1], b))
    elif label == "sn_owner_hotkey":
        # Each chain has its own keys. The live tests check the designated key
        # against the account selected by its command at the finalized height.
        assert s["last_updated"] == silt["height"] and b["before"] != b["after"]
        return "designated account matches the command on each chain"
    else:
        right = b["after"]
        if label.startswith("roster-"):
            suffix = label[7:]
            left = (
                s["capacity"]
                if suffix == "max_allowed_uids"
                else s["replacement"][
                    {
                        "immunity_period": "immunity_blocks",
                        "min_non_immune_uids": "min_nonimmune",
                        "owner_immune_neuron_limit": "owner_protected",
                    }[suffix]
                ]
            )
        elif label.startswith("mechanisms-"):
            split = s["value"]["split"]
            left = len(split) if label.endswith("count") else split
        elif label.startswith("mode-"):
            cfg = s["value"]
            if label == "mode-tempo":
                left = cfg["tempo"]
            elif label == "mode-max_allowed_validators":
                left = cfg["permits"]
            elif label == "mode-epoch_consensus":
                left = cfg["mode"]
            else:
                liquid = cfg["mode"]["YumaLiquid"]
                left = {
                    "mode-liquid_alpha_enabled": True,
                    "mode-alpha_values": [liquid["low"], liquid["high"]],
                    "mode-liquid_alpha_consensus_mode": liquid["consensus"],
                    "mode-alpha_sigmoid_steepness": liquid["steepness"],
                }[label]
        elif label == "commit-enabled":
            left = bool(s["value"]["parameters"]["commit_reveal_period"])
        elif label == "grade-cooldown":
            left = s["value"]["weights_rate_limit"]
        else:
            left = s["parameters"][label]
    assert type(left) is type(right) and left == right, (label, left, right)
    return left


def build():
    old = [
        json.loads(line)
        for line in (BASE / "silt41-vs-local499.jsonl").read_text().splitlines()
    ]
    reference = dispatch(load(BASE / "local499-metadata.json"))
    meta = load(BASE / "silt42-metadata.json")
    native = dispatch(meta)
    targets = native.keys() | {r["action"] for r in silt_variants(meta)}
    policy = review()
    trees = load(BASE / "silt42-cli-trees.json")
    silt_paths = set(trees["siltcli"])
    bt_paths = {r["path"] for r in trees["btcli"]}
    index = defaultdict(list)
    for item in trees["btcli"]:
        for call in item["upstreamCallCandidates"]:
            if not item["hidden"]:
                index[call].append(item["path"])
    receipts = {
        side: load(BASE / ("silt42-" + side + "-receipts.json"))
        for side in ("siltcli", "btcli")
    }
    anchor = load(BASE / "silt42-anchor.json")
    assert len(old) == len(reference) == len({r["call"] for r in old}) == 370
    assert {r["call"] for r in old} == reference.keys()
    assert receipts["siltcli"]["verifiedBySdkNodes"] == 4
    assert receipts["siltcli"]["runtime"] == anchor["runtime"]["specVersion"] == 42
    assert (
        receipts["siltcli"]["genesis"] == anchor["genesis"]
        and receipts["siltcli"]["metadataBlock"] == anchor["block"]
    )
    assert (
        receipts["btcli"]["spec"] == 499
        and receipts["btcli"]["cli"] == trees["distribution"]["bittensor"] == "11.3.8"
    )
    assert (
        receipts["btcli"]["runtimeCodeHash"]
        == load(BASE / "local499-anchor.json")["codeHash"]
    )

    def observation(side, label):
        evidence = receipts[side]["commands"].get(label)
        if not evidence:
            return {"outcome": "unexercised"}
        key = "silt42-" + side + "-receipts.json#/commands/" + label
        if "error" in evidence:
            return {"outcome": "comparison failed", "receipt": key}
        assert (
            evidence.get("hash")
            and evidence.get("height", 0) > 0
            and "state" in evidence
        ), (side, label)
        return {"outcome": "finalized and state checked", "receipt": key}

    records = []
    missing = set()
    for entry in old:
        call = entry["call"]
        ref = reference[call]
        assert (ref["palletIndex"], ref["index"], ref["fields"]) == (
            entry["palletIndex"],
            entry["index"],
            entry["fields"],
        )
        pallet = call.split(".")[0]
        focus = entry["status"] == "no current paired mapping indexed"
        row = dict(
            call=call,
            palletIndex=ref["palletIndex"],
            index=ref["index"],
            fields=ref["fields"],
            previouslyUnmapped=focus,
            historicalIndex=entry["status"],
        )
        if focus:
            if pallet in FACILITIES:
                row.update(
                    disposition="absent facility",
                    detail=FACILITIES[pallet],
                    siltTargets=[],
                    siltCommands=[],
                    btcliCommands=[],
                    scenarios=[],
                )
            else:
                missing.add(call)
                row.update(policy[call])
        else:
            row.update(
                disposition="existing inventory",
                detail="Prior scoped comparison. See v41 row for semantics and evidence.",
                priorRow=call,
                siltTargets=entry["siltVariants"],
                siltCommands=[],
                btcliCommands=[],
                scenarios=[],
            )
            if call in (
                "SubtensorModule.commit_crv3_mechanism_weights",
                "SubtensorModule.commit_timelocked_weights",
                "SubtensorModule.commit_timelocked_mechanism_weights",
            ):
                row.update(
                    disposition="quantum-resistance difference",
                    detail="New drand commitments are disabled on Silt. Historical source correspondence does not enable submission.",
                )
        labels = row.pop("scenarios")
        assert all(t in targets for t in row["siltTargets"]), row
        assert (
            set(row["siltCommands"]) <= silt_paths
            and set(row["btcliCommands"]) <= bt_paths
        ), row
        row["btcliIntentPaths"] = sorted(index[call])
        row["privateV42Comparisons"] = [
            dict(
                scenario=label,
                siltcli=observation("siltcli", silt_case(label)),
                btcli=observation("btcli", label),
            )
            for label in labels
        ]
        for comparison in row["privateV42Comparisons"]:
            label = comparison["scenario"]
            b = receipts["btcli"]["commands"].get(label, {})
            s = receipts["siltcli"]["commands"].get(silt_case(label), {})
            if comparison["btcli"]["outcome"] == "finalized and state checked":
                assert {
                    "call": call,
                    "index": f"0x{ref['palletIndex']:02x}{ref['index']:02x}",
                } in b["dispatch"], (call, b)
            if "state" in s and "state" in b:
                comparison["comparedState"] = compare_state(label, s, b)
                comparison["upstreamPrivileged"] = any(
                    item["call"] == "Sudo.sudo" for item in b["dispatch"]
                )
        records.append(row)
    assert missing == policy.keys(), missing ^ policy.keys()
    prior = [r for r in records if r["previouslyUnmapped"]]
    assert len(prior) == 298

    def paired(r):
        return bool(r["privateV42Comparisons"]) and all(
            c[side]["outcome"] == "finalized and state checked"
            for c in r["privateV42Comparisons"]
            for side in ("btcli", "siltcli")
        )

    summary = dict(
        upstreamLocalSpec=499,
        siltPrivateSpec=42,
        btcli=receipts["btcli"]["cli"],
        upstreamDispatches=len(records),
        previouslyUnmapped=len(prior),
        previouslyIndexed=len(records) - len(prior),
        reviewedDispositions=dict(
            sorted(Counter(r["disposition"] for r in prior).items())
        ),
        newlyReviewedWithComparableWrites=sum(
            bool(r["privateV42Comparisons"]) for r in prior
        ),
        newlyReviewedWithAllListedComparisonsPassing=sum(map(paired, prior)),
        incompleteComparisons=[
            r["call"] for r in prior if r["privateV42Comparisons"] and not paired(r)
        ],
        standaloneSiltPaths=sum(
            p.split()[0] not in ("localnet", "testnet") for p in silt_paths
        ),
        upstreamPathsIncludingAliases=len(bt_paths),
        pairedCommandComparisons=sum(len(r["privateV42Comparisons"]) for r in prior),
    )
    pairs = []
    for row in prior:
        for comp in row["privateV42Comparisons"]:
            label = comp["scenario"]
            pairs.append(
                dict(
                    call=row["call"],
                    scenario=label,
                    siltCommand=receipts["siltcli"]["commands"]
                    .get(silt_case(label), {})
                    .get("command"),
                    btCommand=receipts["btcli"]["commands"]
                    .get(label, {})
                    .get("command"),
                    **{key: value for key, value in comp.items() if key != "scenario"},
                )
            )
    lines("silt42-command-pairs.jsonl", pairs)
    lines("silt42-vs-local499.jsonl", records)
    write("silt42-summary.json", summary)


if __name__ == "__main__":
    build()
