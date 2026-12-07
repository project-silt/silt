"""Record the private-v42 product disposition of each original absent dispatch."""

import json
from collections import Counter
from pathlib import Path

BASE = Path(__file__).resolve().parents[1] / "parity_catalog"
ROOT = BASE.parents[2]


def decisions():
    upstream = [
        json.loads(line) for line in (BASE / "silt42-vs-local499.jsonl").read_text().splitlines()
    ]
    original = {
        r["call"]: r for r in upstream if r["disposition"] in ("absent facility", "absent control")
    }
    rows = {}

    def group(pallet, names, decision, reason, source):
        path = ROOT / source
        assert path.is_file(), path
        for name in names.split():
            call = pallet + "." + name
            assert call in original and call not in rows, call
            old = original[call]
            rows[call] = dict(
                call=call,
                palletIndex=old["palletIndex"],
                index=old["index"],
                original=old["disposition"],
                decision=decision,
                rationale=reason,
                siltSource=source,
            )

    typed = "use scoped Silt workflow"
    omit = "omit from private v42"
    future = "successor design"
    gov = "substrate/runtime/src/sdk/stewards.rs"
    balances = "substrate/runtime/src/economy.rs"
    subnet = "substrate/runtime/src/subnets/lifecycle.rs"
    stake = "substrate/runtime/src/delegation.rs"
    market = "substrate/runtime/src/market.rs"
    grades = "substrate/runtime/src/epochs/grade_policy.rs"
    scp = "substrate/runtime/src/sdk/scp.rs"

    def sub(names, choice, why, source):
        group("SubtensorModule", names, choice, why, source)

    def admin(names, choice, why, source):
        group("AdminUtils", " ".join("sudo_set_" + s for s in names.split()), choice, why, source)

    group(
        "Balances",
        "force_transfer force_unreserve force_set_balance force_adjust_total_issuance",
        omit,
        "Keep native balances under the spending keys and the protocol issuance rules. Release stewardship grants no arbitrary balance editor.",
        gov,
    )
    group(
        "Balances",
        "upgrade_accounts",
        omit,
        "Account layout changes belong to a versioned state migration. A user-triggered FRAME account upgrade has no role in this ledger.",
        "substrate/runtime/src/lib.rs",
    )
    group(
        "Balances",
        "burn",
        omit,
        "Protocol charges and registration burns have defined destinations. A discretionary native burn adds a different supply operation.",
        balances,
    )
    sub(
        "root_register claim_root sudo_set_root_claim_threshold",
        omit,
        "SCP attendance and subnet rewards have separate eligibility and payment rules. Keep the Bittensor root-dividend ledger outside these flows.",
        scp,
    )
    sub(
        "faucet",
        omit,
        "Fund private wallets in the fixture genesis or by transfer. A public minting call would alter the supply rules.",
        balances,
    )
    sub(
        "dissolve_network root_dissolve_network",
        omit,
        "Live subnets can have holders, orders and outstanding positions. Keep their identities and claims durable in v42.",
        subnet,
    )
    sub(
        "register_leased_network terminate_lease",
        omit,
        "Registration and custody transfer already identify a responsible owner. Adding leases would introduce a second lifetime and termination policy.",
        subnet,
    )
    sub(
        "update_symbol",
        omit,
        "The Silt ticker is an asset identifier in balances, orders and staking positions. Renaming it requires asset migration.",
        market,
    )
    sub(
        "set_identity",
        omit,
        "Keep account nicknames local and publish the subnet profile through the subnet owner.",
        "substrate/runtime/src/subnets/identity.rs",
    )
    sub(
        "swap_stake",
        typed,
        "Same-subnet validator changes use a delegation switch. Across assets the holder needs funded order-book liquidity and separate position changes; there is no atomic cross-subnet stake swap.",
        stake,
    )
    sub(
        "stake_into_basket swap_basket swap_basket_many",
        omit,
        "Keep individually priced assets and explicit holder-selected positions. A pooled basket would add allocation, redemption and pricing rules.",
        market,
    )
    sub(
        "recycle_alpha burn_alpha add_stake_burn",
        omit,
        "Keep alpha debits and emission burns tied to their defined operations. Voluntary burning or recycling into a pool changes the subnet economy.",
        "substrate/runtime/src/epochs.rs",
    )
    sub(
        "enable_voting_power_tracking disable_voting_power_tracking sudo_set_voting_power_ema_alpha",
        omit,
        "SCP finality follows the certified quorum configuration. An additional stake-voting ledger is outside the v42 governance design.",
        scp,
    )
    sub(
        "lock_stake move_lock set_perpetual_lock set_reject_locked_alpha set_reject_staking_hotkey_growth",
        omit,
        "Keep subnet positions redeemable under Silt's share rules. Perpetual and transferable locks would change holder exit rights.",
        stake,
    )
    sub(
        "transfer_stake_and_hotkey",
        typed,
        "Custody handoff and work-key rotation use explicit acceptance. Preserve the stable staking identity and its holders through that workflow.",
        "substrate/runtime/src/migration.rs",
    )
    sub(
        "add_collateral set_min_collateral",
        omit,
        "Work enrollment and service escrow have explicit payment rules. Omit the separate TAO collateral and drain ledger.",
        "substrate/runtime/src/services.rs",
    )
    sub(
        "feed_tao_usd_price mint_gamma mint_gamma_with_stake move_gamma close_gamma_deposit set_gamma_deposit_daily_spend_cap spend_gamma deposit_gamma withdraw_gamma transfer_gamma",
        omit,
        "Gamma requires a price oracle, collateralized issuance and a second spending ledger. Keep it outside the SILT and subnet-alpha asset model.",
        balances,
    )
    sub(
        "set_service",
        typed,
        "Operators can publish a registered authenticated endpoint, and providers can offer paid services in escrow. A free-form URL cannot establish the worker's identity.",
        "substrate/runtime/src/epochs/serving.rs",
    )

    group(
        "Utility",
        "batch force_batch if_else",
        omit,
        "Keep per-operation success, fees and receipts explicit. Bittensor's partial or conditional dispatch can change state even when another item fails.",
        "substrate/runtime/src/lib.rs",
    )
    group(
        "Utility",
        "as_derivative as_protected_derivative as_safe_derivative dispatch_as dispatch_as_fallible with_weight",
        omit,
        "Preserve the actual spending authority and runtime-calculated work bounds. An unrestricted derivative or origin-changing dispatcher would broaden both.",
        "substrate/runtime/src/sdk.rs",
    )
    group(
        "Sudo",
        "sudo sudo_unchecked_weight set_key sudo_as remove_key",
        omit,
        "Use the narrowly authorized, signed steward transition for releases. Omit a key that can dispatch arbitrary root calls.",
        gov,
    )
    group(
        "Multisig",
        "as_multi_threshold_1 as_multi approve_as_multi cancel_as_multi poke_deposit as_multi_threshold_1_safe as_multi_safe approve_as_multi_safe cancel_as_multi_safe poke_deposit_safe",
        future,
        "Shared custody is a distinct wallet use case. A successor can implement threshold approval with enrolled PQ signers, bounded approval state, cancellation and replay protection. SCP block signatures confer no spending authority.",
        "substrate/runtime/src/account_auth.rs",
    )
    group(
        "Preimage",
        "note_preimage unnote_preimage request_preimage unrequest_preimage ensure_updated",
        omit,
        "Retain domain-specific commitments for grades and steward proposals. A general deposit-backed blob registry is a separate service.",
        "substrate/runtime/src/epochs/commit_reveal.rs",
    )
    group(
        "Scheduler",
        "schedule cancel schedule_named cancel_named schedule_after schedule_named_after set_retry set_retry_named cancel_retry cancel_retry_named",
        typed,
        "Epoch boundaries and release heights activate typed changes. Keep scheduling and cancellation inside the feature that validates the change.",
        "substrate/runtime/src/epochs/scheduler.rs",
    )
    group(
        "Proxy",
        "proxy add_proxy remove_proxy remove_proxies create_pure kill_pure announce remove_announcement reject_announcement proxy_announced poke_deposit set_real_pays_fee create_protected_pure create_safe_pure kill_safe_pure",
        typed,
        "Use fee sponsorship, mechanism-scoped grading grants and role-specific custody transfer for the supported user tasks. Omit general delegation of account dispatch.",
        "substrate/runtime/src/epochs/weight_delegates.rs",
    )
    group(
        "Commitments",
        "set_commitment set_max_space set_commitment_to",
        omit,
        "Keep graded work bound to a subnet and signer. A generic per-account data channel adds storage and pricing decisions.",
        "substrate/runtime/src/epochs/commit_reveal.rs",
    )
    group(
        "SafeMode",
        "enter force_enter extend force_extend force_exit force_slash_deposit release_deposit force_release_deposit",
        omit,
        "A deposit-controlled global freeze gives third parties new power over spending and liveness. Keep it outside v42.",
        gov,
    )
    group(
        "Crowdloan",
        "create contribute withdraw finalize refund dissolve update_min_contribution update_end update_cap set_max_contribution",
        omit,
        "A fundraising pallet introduces campaign custody, deadlines and refunds. Existing subnet registration has a different funding model.",
        subnet,
    )
    group(
        "Swap",
        "set_fee_rate toggle_user_liquidity add_liquidity remove_liquidity modify_position disable_lp",
        typed,
        "Liquidity providers post funded bids and asks. Silt settles at executable prices and holds per-order collateral; LP ranges and pool fees do not map to that model.",
        market,
    )
    group(
        "Contracts",
        "call_old_weight instantiate_with_code_old_weight instantiate_old_weight upload_code remove_code set_code call instantiate_with_code instantiate migrate",
        omit,
        "Keep supported services in typed payment and escrow workflows. A general VM introduces deployment, gas pricing and migration semantics.",
        "substrate/runtime/src/services.rs",
    )
    group(
        "MevShield",
        "announce_next_key submit_encrypted store_encrypted set_max_pending_extrinsics_number set_on_initialize_weight set_stored_extrinsic_lifetime set_max_extrinsic_weight",
        omit,
        "Private v42 authenticates the connection to the node. It offers no encrypted-mempool or proposer-blind ordering guarantee. A future shield would need a distinct PQ protocol.",
        "substrate/clients/PRIVATE-WORK.md",
    )
    group(
        "LimitOrders",
        "cancel_order",
        typed,
        "A maker can cancel a funded standing order using MarketCall.Cancel. Bittensor cancels its separate signed-order authorization.",
        market,
    )
    group(
        "LimitOrders",
        "execute_orders execute_batched_orders prune_linked_output authorize_order set_pallet_status",
        omit,
        "Silt matches funded orders at dispatch. Omit relayer authorization, linked-output pruning and the global switch for Bittensor's off-chain order protocol.",
        market,
    )
    group(
        "HashedAccounts",
        "register check_registered register_derived register_derived_sponsored check_derived check_registration_deposit",
        omit,
        "Use enrolled Silt wallet identities and role-scoped keys. Descriptor deposits and derived-account registration belong to a different account model.",
        "substrate/runtime/src/account_auth.rs",
    )

    admin(
        "evm_chain_id",
        omit,
        "There is no EVM execution or chain-ID authentication domain in the private runtime.",
        "substrate/runtime/src/sdk.rs",
    )
    group(
        "AdminUtils",
        "sudo_toggle_evm_precompile",
        omit,
        "An EVM precompile switch requires an EVM runtime. No such execution environment is included.",
        "substrate/runtime/src/sdk.rs",
    )
    admin(
        "collateral_lock_share collateral_drain_ratio",
        omit,
        "These parameters govern the omitted collateral subsystem.",
        "substrate/runtime/src/services.rs",
    )
    admin(
        "basket_min_trade_tao basket_concentration_cap basket_trading_enabled basket_trading_frozen basket_daily_turnover_cap basket_liquidity_cap basket_claim_dust basket_trade_max_slippage_bps basket_trade_refill_blocks basket_trade_price_reference",
        omit,
        "These settings apply to a pooled basket. Silt's funded order book enforces owner-specified prices and quantities.",
        market,
    )
    admin(
        "hashed_accounts_enabled hashed_account_registration_deposit",
        omit,
        "These switches belong to the omitted hashed-account descriptor registry.",
        "substrate/runtime/src/account_auth.rs",
    )
    admin(
        "tao_usd_price_oracle subnet_gamma_enabled gamma_enabled subnet_gamma_emission_whitelisted",
        omit,
        "The omitted gamma and collateral ledger would require a protocol price feed. Native SILT and alpha flows use no TAO/USD oracle.",
        balances,
    )

    admin(
        "tx_rate_limit owner_hparam_rate_limit admin_freeze_window",
        omit,
        "Use nonces, block resource limits and operation-specific policy timing. Omit an independent root-controlled submission or freeze window.",
        "substrate/runtime/src/sdk.rs",
    )
    admin(
        "network_rate_limit network_immunity_period network_min_lock_cost lock_reduction_interval subnet_limit",
        typed,
        "Silt's registration price, authorization and lifetime are enforced by its own registration rules. Omit independent stock root setters for those rules.",
        subnet,
    )
    admin(
        "dissolve_network_schedule_duration",
        omit,
        "There is no v42 subnet dissolution operation to schedule.",
        subnet,
    )
    admin(
        "stake_threshold nominator_min_required_stake",
        omit,
        "SCP quorum selection and subnet permit selection use separate rules. Keep Bittensor's network-wide staking thresholds outside both.",
        stake,
    )
    admin(
        "toggle_transfer subtoken_enabled",
        omit,
        "A global or per-subnet administrative switch over holder transfers would change the guarantees of the existing asset ledger.",
        balances,
    )
    admin(
        "rao_recycled recycle_or_burn ck_burn",
        omit,
        "Route charges and burns through the defined economic operation. Omit discretionary root changes to recycling and holder burn policy.",
        balances,
    )
    admin(
        "activity_cutoff_factor rho bonds_reset_enabled yuma3_enabled",
        typed,
        "Use Silt's versioned scoring mode and explicit grade or epoch policy. Coefficients and persistent bond histories are defined by that implementation.",
        "substrate/runtime/src/epochs/scoring.rs",
    )
    admin(
        "commit_reveal_version max_timelocked_commits_per_hotkey",
        omit,
        "Private v42 rejects new drand-timed grades. Manual salted commitments follow the versioned Silt rules.",
        "substrate/runtime/src/epochs/timed_grades.rs",
    )
    admin(
        "subnet_moving_alpha ema_price_halving_period tao_flow_cutoff tao_flow_normalization_exponent emission_bar_quantile emission_bar_rank emission_gate_exponent tao_flow_smoothing_factor net_tao_flow_enabled subnet_emission_enabled subnet_emission_weights subnet_emission_weights_v2 subnet_emission_weights_rate_limit",
        omit,
        "Keep subnet payouts under the Silt issuance and settlement rules. Importing TAO-flow pricing, gates or root emission weights would alter who earns the subsidy.",
        "substrate/runtime/src/epochs.rs",
    )
    admin(
        "burn_half_life burn_increase_mult",
        typed,
        "Admission uses the subnet's signed price or proof policy. Keep the published rule and its version instead of a root-controlled burn curve.",
        "substrate/runtime/src/subnets/policy.rs",
    )
    admin(
        "owner_cut_auto_lock_enabled",
        omit,
        "Keep the owner's payout in its authorized destination. A forced lock changes withdrawal rights.",
        stake,
    )
    admin(
        "max_epochs_per_block",
        omit,
        "Bound settlement work in the runtime scheduler and change the bound through runtime review.",
        "substrate/runtime/src/epochs/scheduler.rs",
    )
    admin(
        "commit_burn_enabled commit_burn_min commit_burn_max commit_burn_half_life commit_burn_increase_mult",
        omit,
        "No independent generic commitment-burn market is enabled. Grading commitments use the Silt transaction fee and grading policy.",
        grades,
    )
    assert set(rows) == set(original), set(rows) ^ set(original)
    assert Counter(row["original"] for row in rows.values()) == {
        "absent facility": 175,
        "absent control": 44,
    }
    return [rows[r["call"]] for r in upstream if r["call"] in rows]


if __name__ == "__main__":
    rows = decisions()
    (BASE / "silt42-facility-decisions.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows))
    print(dict(Counter(r["decision"] for r in rows)))
