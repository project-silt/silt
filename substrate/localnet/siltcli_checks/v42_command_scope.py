"""Scope private parity by the actual stock command handler, shared across its aliases."""

COMPARE = "compare user workflow"
DIFFERENT = "compare an intentional difference"
STOCK = "stock-specific facility"
LOCAL = "client-specific tooling"
FUTURE = "private successor requirement"


def command_scope(handler, candidates):
    def result(scope, family):
        return {"scope": scope, "family": family}

    if handler.startswith("intent:"):
        name = handler.split(":", 1)[1]
        if name == "Batch":
            return result(
                FUTURE,
                "bounded all-or-nothing execution; partial and conditional batch forms are omitted",
            )
        if name.startswith("Multisig"):
            return result(FUTURE, "shared custody")
        if any(
            facility in name
            for facility in (
                "Gamma",
                "Crowdloan",
                "Evm",
                "Basket",
                "Collateral",
                "Lease",
                "ClaimRoot",
                "RootClaim",
                "RootRegister",
            )
        ):
            return result(STOCK, "stock asset, contract, root reward or collateral facility")
        if name in (
            "ServeAxon",
            "ServeAxonTls",
            "CommitWeights",
            "SetWeights",
            "SetAutoStake",
            "SwapHotkey",
            "SwapColdkey",
            "SwapColdkeyAnnounced",
            "AssociateHotkey",
            "CommitWeightHash",
            "RevealWeights",
            "AnnounceColdkeySwap",
            "PowRegister",
            "AuthorizeOrder",
            "CancelOrder",
            "UnstakeAll",
            "UnstakeAllAlpha",
            "TransferAll",
            "MoveSwapStake",
            "SwapStake",
        ):
            return result(DIFFERENT, "v42 signature, execution, custody or economic rules")
        decisions = set(candidates.values())
        assert decisions, (handler, candidates)
        if decisions <= {
            "omit from private v42",
            "upstream deprecated",
            "outside pinned dispatch metadata",
        }:
            return result(STOCK, "upstream dispatch or deprecated interface")
        if decisions <= {"successor design"}:
            return result(FUTURE, "shared custody")
        if decisions & {
            "use scoped Silt workflow",
            "SCP difference",
            "quantum-resistance difference",
            "consensus difference",
            "runtime field only",
            "partial semantics",
            "omit from private v42",
        }:
            return result(DIFFERENT, "see each candidate dispatch in this row")
        return result(COMPARE, "typed transaction intent")
    if handler.startswith("read:"):
        name = handler.split(":", 1)[1]
        if name == "multisig":
            return result(FUTURE, "shared wallet approvals")
        if name in set(
            """accepts_locked_alpha associated_evm_key basket_position basket_trading_status channel_commitment coldkey_lock collateral_policy commit_burn commitment commitments crowdloan crowdloan_contributors crowdloans gamma_balances gamma_deposit gamma_deposits gamma_spent hotkey_conviction lease leases locks_for_coldkey locks_for_hotkey mev_shield_next_key miner_collateral most_convicted_hotkey quote_mint_gamma quote_mint_gamma_with_stake revealed_commitment root_basket_owed root_basket_owed_breakdown root_basket_portfolio root_basket_total_nav root_baskets root_claim_threshold subnet_collateral subnet_convictions subnet_emission_enabled subnet_emission_weights subnet_gamma_emission_whitelisted subnet_tao_flows tao_usd_price validator_basket validator_basket_nav validator_basket_summary""".split()
        ):
            return result(STOCK, "stock asset, market, admission or governance facility")
        if name in set(
            """alpha_price alpha_prices auto_stake auto_stake_all bonds burn childkey_threshold_suspended coldkey_swap_announcement delegate delegate_take delegated delegates difficulty existential_deposit hotkey_identities identity is_delegate is_fast_blocks proxies proxy_announcements quote_stake quote_unstake services stake_availability stake_availability_for_coldkey stake_value_for_coldkey stake_value_for_coldkeys timelocked_weight_commits tx_rate_limit""".split()
        ):
            return result(DIFFERENT, "query depends on chain-specific policy or representation")
        if name in set(
            """balance balances block_info block_time blocks_since_last_step blocks_since_last_update blocks_until_next_epoch children commit_reveal_enabled epoch_status hotkey_owner immunity_period max_weight_limit mech_weight_delegate mechanism_count mechanism_emission_split metagraph min_allowed_weights netuids_for_hotkey neurons next_epoch_start_block owned_hotkeys parents pending_children reveal_period stake stake_for_coldkey stake_for_coldkeys staking_hotkeys subnet subnet_hyperparameters subnet_identity subnet_names subnet_registration_cost subnet_start_schedule subnet_state subnet_states subnets timestamp token_symbols total_alpha_staked uid weights weights_rate_limit""".split()
        ):
            return result(COMPARE, "account, subnet or finalized chain read")
        raise ValueError(handler)
    group, method = handler.removeprefix("bittensor.cli.commands.").rsplit(".", 1)
    if method == "stake_wizard":
        return result(LOCAL, "stock CLI guide to stake commands")
    if group.startswith("evm.") or group in (
        "crowd",
        "lock",
        "gamma",
        "collateral",
        "commitments",
        "subnet_emission",
        "root",
        "root_move",
        "root_swap",
    ):
        return result(STOCK, "stock " + group.split(".")[0] + " facility")
    if group == "multisig":
        return result(FUTURE, "shared wallet approvals")
    if group in ("extension", "bittensor.cli.main", "misc") or method.startswith("keychain_"):
        return result(LOCAL, "stock client integration, convenience or platform tooling")
    if group in ("timelock", "services", "proxy", "upgrade", "bittensor.cli.call"):
        return result(DIFFERENT, "chain-specific authorization and service model")
    if group == "wallet":
        if method == "wallet_history":
            return result(LOCAL, "stock CLI depends on its mainnet-only transfer indexer")
        if method == "register_wallet":
            return result(
                DIFFERENT, "stock hashed-key registration and Silt native ML-DSA account derivation"
            )
        if method in (
            "wallet_balance",
            "wallet_transfer",
            "list_wallets",
            "show_wallet",
            "new_hotkey",
            "wallet_overview",
            "wallet_registrations",
            "neuron_overview",
            "wallet_history",
            "wallet_inspect",
        ):
            return result(COMPARE, "wallet balances, activity or subnet membership")
        return result(DIFFERENT, "ML-DSA wallet identity, custody and key handling")
    if group == "subnets" and method == "subnet_conviction":
        return result(STOCK, "stock conviction locks")
    if group == "sudo" and method in (
        "set_symbol",
        "trim_null_subnet",
        "trim_null_subnet_batch",
        "trim_subnet",
        "stake_burn",
    ):
        return result(DIFFERENT, "v42 asset, supply and roster policy")
    if group == "stake" and method in ("auto_stake_list", "set_auto_stake"):
        return result(DIFFERENT, "SCP attendance earnings and opt-in market buys")
    if group == "weights" and method in (
        "commit_weight_hash",
        "commit_weights",
        "reveal_weights",
        "set_weights",
    ):
        return result(DIFFERENT, "manual PQ-signed grade commitment or direct grade")
    if group == "axon":
        return result(DIFFERENT, "authenticated worker endpoint publication")
    if group in (
        "stake",
        "sudo",
        "subnets",
        "weights",
        "config",
        "addresses",
        "bittensor.cli.stake_sweep.stake_remove_command.<locals>",
    ):
        return result(COMPARE, "subnet, wallet or local configuration task")
    raise ValueError(handler)
