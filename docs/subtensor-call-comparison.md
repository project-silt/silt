# SubtensorModule dispatch comparison

Finney runtime 498 at block 9,657,172, upstream release 499, and the Silt mainnet launch runtime. Every upstream call index appears once. A related Silt dispatch identifies the nearest function we found. All of them use a different wire interface. A missing entry means the inspected Silt command and dispatch inventory had no corresponding operation. Runtime reads, events and storage layouts need separate compatibility tests.

The launch-runtime table below is historical. On the local Silt v37 candidate, upstream indices 170–173 map to `Epoch.SetMechWeightDelegate`, `Epoch.SetMechanismWeightsFor`, `Epoch.CommitMechanismWeightsFor` and `Epoch.RevealMechanismWeightsFor`. For index 174 the v37 runtime rejects new drand timed commitments. Silt offers manual salted commit/reveal for private delegated grades. [Current candidate and comparison](v37-authentication-and-parity.md)

| Index | SubtensorModule call | Silt call or status | Difference |
|---:|---|---|---|
| 0 | `set_weights` | `Epoch.SetWeightsVersioned` | Work key, policy constraints, signed payload and settlement differ. |
| 2 | `add_stake` | `Delegation.Stake / BuyAndStake` | Silt delegates owned alpha or purchases it from funded orders. |
| 3 | `remove_stake` | `Delegation.Withdraw / WithdrawAndSell` | Silt returns alpha unless an explicit funded sale is requested. |
| 4 | `serve_axon` | `Epoch.ServeAxon` | Silt publishes endpoint information under its work-key format. |
| 5 | `serve_prometheus` | Missing | No matching TLS certificate or Prometheus endpoint extrinsic. |
| 6 | `register` | `Subnet.RegisterUid` | This upstream legacy entry ignores its old proof fields and routes to paid registration. Silt uses the chosen admission policy. |
| 7 | `burned_register` | `Subnet.RegisterUid` | Silt admission may be free, fee-based or PoW; the signed cap uses gate currency. |
| 40 | `serve_axon_tls` | Missing | No matching TLS certificate or Prometheus endpoint extrinsic. |
| 59 | `register_network` | `Subnet.Register` | Requires explicit ticker and rules, starts the epoch clock, omits owner hotkey UID 0 and queue. |
| 60 | `faucet` (source only at this snapshot) | Dev feature | Subtensor's feature-gated test faucet is absent from sampled Finney metadata; Silt practice chains mine funds. |
| 61 | `dissolve_network` | Intentional Silt difference | Registered subnets retain their permanent netuids. |
| 62 | `root_register` | Missing | No corresponding Bittensor root-subnet participation or claims. |
| 65 | `decrease_take` | `Delegation.SetCommission / Epoch.SetHotkeyCommission` | Silt sets the rate explicitly and snapshots it for an epoch. |
| 66 | `increase_take` | `Delegation.SetCommission / Epoch.SetHotkeyCommission` | Silt sets the rate explicitly and snapshots it for an epoch. |
| 67 | `set_children` | `Epoch.SetChildren / SetChildTake` | Different authorization and activation schedule. |
| 68 | `set_identity` | Missing | No matching on-chain identity record and dispatch. |
| 69 | `sudo_set_tx_childkey_take_rate_limit` | Missing | No corresponding childkey administrative dispatch. |
| 70 | `swap_hotkey` | `Epoch.PrepareHotkey / AcceptHotkey / RetireHotkey` | Scoped Silt association, consent and retirement differ from Bittensor ownership operations. |
| 71 | `swap_coldkey` | `Custody.Offer / Accept / Cancel` | A Silt role handover does not transfer a whole account with its assets and affiliations. |
| 72 | `swap_hotkey_v2` | `Epoch.PrepareHotkey / AcceptHotkey / RetireHotkey` | Scoped Silt association, consent and retirement differ from Bittensor ownership operations. |
| 73 | `schedule_swap_coldkey` | `Custody.Offer / Accept / Cancel` | A Silt role handover does not transfer a whole account with its assets and affiliations. |
| 75 | `set_childkey_take` | `Epoch.SetChildren / SetChildTake` | Different authorization and activation schedule. |
| 76 | `sudo_set_min_childkey_take` | Missing | No corresponding childkey administrative dispatch. |
| 77 | `sudo_set_max_childkey_take` | Missing | No corresponding childkey administrative dispatch. |
| 78 | `set_subnet_identity` | Missing | No matching on-chain identity record and dispatch. |
| 79 | `register_network_with_identity` | `Subnet.Register` | Silt cannot attach the Bittensor subnet identity record. |
| 80 | `batch_set_weights` | Missing | Individual Silt rows exist; no equivalent batch dispatch. |
| 83 | `unstake_all` | `Delegation.Withdraw` | All can close one position; no matching bulk operation across networks. |
| 84 | `unstake_all_alpha` | `Delegation.Withdraw` | All can close one position; no matching bulk operation across networks. |
| 85 | `move_stake` | `stake move` / `Delegation.Switch` | The coldkey can move a partial or full position between two enrolled hotkeys on one subnet. Cross-subnet conversion remains open. [Signed moves](../substrate/localnet/verified-silt-v36-stake-move.json) |
| 86 | `transfer_stake` | Missing | No corresponding custody-to-custody transfer of a staked position and key. |
| 87 | `swap_stake` | Pool-dependent | Cross-asset pool or basket routing has no matching dispatch. Silt trades use funded orders. |
| 88 | `add_stake_limit` | `Delegation.Stake / BuyAndStake` | Silt delegates owned alpha or purchases it from funded orders. |
| 89 | `remove_stake_limit` | `Delegation.Withdraw / WithdrawAndSell` | Silt returns alpha unless an explicit funded sale is requested. |
| 90 | `swap_stake_limit` | Pool-dependent | Cross-asset pool or basket routing has no matching dispatch. Silt trades use funded orders. |
| 91 | `try_associate_hotkey` | `Epoch.PrepareHotkey / AcceptHotkey / RetireHotkey` | Scoped Silt association, consent and retirement differ from Bittensor ownership operations. |
| 92 | `start_call` | Missing | Silt has no owner activation gate or first-emission dispatch. |
| 93 | `associate_evm_key` | Intentional Silt difference | Ethereum accounts, signatures and EVM execution are outside Silt’s protocol. |
| 96 | `commit_weights` | `Epoch.CommitWeights / RevealWeights` | Silt uses a separate commitment encoding, reveal file and chain-specific signer. |
| 97 | `reveal_weights` | `Epoch.CommitWeights / RevealWeights` | Silt uses a separate commitment encoding, reveal file and chain-specific signer. |
| 98 | `batch_reveal_weights` | Missing | Individual Silt rows exist; no equivalent batch dispatch. |
| 100 | `batch_commit_weights` | Missing | Individual Silt rows exist; no equivalent batch dispatch. |
| 101 | `recycle_alpha` | Missing | Voting to burn a future miner allocation differs from burning or recycling existing alpha. |
| 102 | `burn_alpha` | Missing | Voting to burn a future miner allocation differs from burning or recycling existing alpha. |
| 103 | `remove_stake_full_limit` | `Delegation.Withdraw / WithdrawAndSell` | Silt returns alpha unless an explicit funded sale is requested. |
| 109 | `set_pending_childkey_cooldown` | Missing | No corresponding childkey administrative dispatch. |
| 110 | `register_leased_network` | Missing | No leased-subnet registration or termination. |
| 111 | `terminate_lease` | Missing | No leased-subnet registration or termination. |
| 112 | `update_symbol` | Missing | The Silt asset key is its immutable ticker. |
| 113 | `commit_timelocked_weights` | `Epoch.CommitTimedWeights` | Timed grade publication and the funded reveal relay differ. |
| 114 | `set_coldkey_auto_stake_hotkey` | `Delegation.SetRewardDestination` | Silt redirects miner income on one asset; coverage and signer differ. |
| 115 | `commit_mechanism_weights` | `Epoch.MechanismGrade` | Scoped commits and reveals use a nested Silt call. |
| 116 | `reveal_mechanism_weights` | `Epoch.MechanismGrade` | Scoped commits and reveals use a nested Silt call. |
| 117 | `commit_crv3_mechanism_weights` | `Epoch.MechanismGrade` | Silt exposes a timed mechanism grade; ciphertext and acceptance are separate checks. |
| 118 | `commit_timelocked_mechanism_weights` | `Epoch.MechanismGrade` | Silt exposes a timed mechanism grade; ciphertext and acceptance are separate checks. |
| 119 | `set_mechanism_weights` | `Epoch.SetMechanismWeights` | Mechanism-scoped scoring exists under Silt's epoch protocol. |
| 120 | `root_dissolve_network` | Intentional Silt difference | Registered subnets retain their permanent netuids. |
| 121 | `claim_root` | Missing | No corresponding Bittensor root-subnet participation or claims. |
| 124 | `sudo_set_root_claim_threshold` | Missing | No corresponding Bittensor root-subnet participation or claims. |
| 125 | `announce_coldkey_swap` | `Custody.Offer / Accept / Cancel` | A Silt role handover does not transfer a whole account with its assets and affiliations. |
| 126 | `swap_coldkey_announced` | `Custody.Offer / Accept / Cancel` | A Silt role handover does not transfer a whole account with its assets and affiliations. |
| 127 | `dispute_coldkey_swap` | Missing | No equivalent disputed account migration or destination reservations. |
| 128 | `reset_coldkey_swap` | Missing | No equivalent disputed account migration or destination reservations. |
| 129 | `enable_voting_power_tracking` | Missing | No equivalent voting power tracking API. |
| 130 | `disable_voting_power_tracking` | Missing | No equivalent voting power tracking API. |
| 131 | `sudo_set_voting_power_ema_alpha` | Missing | No equivalent voting power tracking API. |
| 132 | `add_stake_burn` | Missing | Voting to burn a future miner allocation differs from burning or recycling existing alpha. |
| 133 | `clear_coldkey_swap_announcement` | Missing | No equivalent disputed account migration or destination reservations. |
| 134 | `register_limit` | `Subnet.RegisterUid` | Silt admission may be free, fee-based or PoW; the signed cap uses gate currency. |
| 135 | `set_auto_parent_delegation_enabled` | Missing | No corresponding childkey administrative dispatch. |
| 136 | `lock_stake` | Missing | No matching conviction lock or incoming-stake rejection mechanism. |
| 137 | `move_lock` | Missing | No matching conviction lock or incoming-stake rejection mechanism. |
| 138 | `set_perpetual_lock` | Missing | No matching conviction lock or incoming-stake rejection mechanism. |
| 139 | `set_tempo` | `Epoch.ScheduleConfig` | Silt schedules parameters at a settled boundary and uses different bounds. |
| 140 | `set_activity_cutoff_factor` | `Epoch.ScheduleConfig` | Silt stores an absolute cutoff in blocks. |
| 141 | `trigger_epoch` | `Epoch.Settle` | Silt settles an already-due window. It cannot force an early epoch. |
| 142 | `set_reject_locked_alpha` | Missing | No matching conviction lock or incoming-stake rejection mechanism. |
| 143 | `transfer_stake_and_hotkey` | Missing | No corresponding custody-to-custody transfer of a staked position and key. |
| 144 | `add_collateral` | Missing | No corresponding miner collateral lock and release system. |
| 145 | `set_min_collateral` | Missing | No corresponding miner collateral lock and release system. |
| 147 | `stake_into_basket` | Pool-dependent | Cross-asset pool or basket routing has no matching dispatch. Silt trades use funded orders. |
| 148 | `claim_root_with_hotkey` | Missing | No corresponding Bittensor root-subnet participation or claims. |
| 149 | `move_stake_limit` | `Delegation.Switch` | Switch changes validator for a holding of the same Silt alpha. |
| 150 | `swap_basket` | Pool-dependent | Cross-asset pool or basket routing has no matching dispatch. Silt trades use funded orders. |
| 151 | `swap_basket_many` | Pool-dependent | Cross-asset pool or basket routing has no matching dispatch. Silt trades use funded orders. |
| 152 | `pow_register` | `Subnet.RegisterUid` | Silt admission PoW is a subnet-selected policy; signer, proof and pricing differ. |
| 153 | `set_reject_staking_hotkey_growth` | Missing | No matching conviction lock or incoming-stake rejection mechanism. |
| 154 | `release_own_coldkey_swap_destination_reservation` | Missing | No equivalent disputed account migration or destination reservations. |
| 155 | `announce_coldkey_swap_v2` | `Custody.Offer / Accept / Cancel` | A Silt role handover does not transfer a whole account with its assets and affiliations. |
| 156 | `reset_coldkey_swap_keep_locked` | Missing | No equivalent disputed account migration or destination reservations. |
| 157 | `feed_tao_usd_price` | Missing | No corresponding price-feed dispatch. |
| 160 | `move_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 161 | `close_gamma_deposit` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 163 | `set_gamma_deposit_daily_spend_cap` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 166 | `mint_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 167 | `mint_gamma_with_stake` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 168 | `spend_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 169 | `set_service` | Missing | Bittensor service metadata differs from Silt's paid job contracts. |
| 170 | `set_mech_weight_delegate` | Missing | No corresponding third-party delegated mechanism-weight submission. |
| 171 | `set_mechanism_weights_for` | Missing | No corresponding third-party delegated mechanism-weight submission. |
| 172 | `commit_mechanism_weights_for` | Missing | No corresponding third-party delegated mechanism-weight submission. |
| 173 | `reveal_mechanism_weights_for` | Missing | No corresponding third-party delegated mechanism-weight submission. |
| 174 | `commit_timelocked_mechanism_weights_for` | Missing | No corresponding third-party delegated mechanism-weight submission. |
| 175 | `deposit_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 176 | `withdraw_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 177 | `transfer_gamma` | Missing | No corresponding Bittensor gamma deposit or payment operation. |
| 178 | `disassociate_hotkey` (source only at this snapshot) | `Epoch.PrepareHotkey / AcceptHotkey / RetireHotkey` | Scoped Silt association, consent and retirement differ from Bittensor ownership operations. |

A signed v36 test backed an ordinary UID with one alpha and nominated a chain validator with 0.2 SILT. Its self-score failed at block 60. The subnet elected it at block 78 while its row was still empty, and the same self-score succeeded at block 79. The first deposit to its registered hotkey succeeded without a prior reward or commission call. [Validator election and first-deposit receipts](../substrate/localnet/verified-silt-v36-validator-election.json)
