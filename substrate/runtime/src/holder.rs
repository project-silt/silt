//! Economic reads exposed by SiltApi_holder_query. Each request addresses a
//! known record or a single bounded book/page at the caller's chosen block hash.
use crate::{economy, market, services, staking, subnets, Account, Runtime};
use alloc::{boxed::Box, string::String, vec::Vec};
use codec::{Decode, Encode};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use subnets::AssetId;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize, Deserialize)]
pub enum Query {
    Supply,
    Account {
        account: Account,
    },
    Holding {
        asset: AssetId,
        account: Account,
    },
    Subnet {
        asset: AssetId,
    },
    Subnets {
        after: Option<AssetId>,
        limit: u32,
    },
    Receipt {
        tx: [u8; 32],
    },
    Book {
        asset: AssetId,
    },
    FeeQuote {
        asset: AssetId,
        payer: Account,
        min_price: u64,
    },
    PathQuote {
        payer: Account,
        sell: AssetId,
        buy: AssetId,
        min_output: u64,
        book_fee: Option<market::BookFee>,
    },
    Grant {
        sponsor: Account,
        worker: Account,
        nonce: u64,
    },
    Offer {
        id: services::Id,
    },
    Purchase {
        id: services::Id,
    },
    Maturity {
        height: u32,
    },
    SubnetValidators {
        asset: AssetId,
        after: Option<Account>,
        limit: u32,
    },
    SubnetPosition {
        asset: AssetId,
        holder: Account,
        validator: Account,
    },
    SubnetEpoch {
        asset: AssetId,
    },
    RewardBuyPlan {
        account: Account,
    },
    RewardDestination {
        asset: AssetId,
        account: Account,
    },
    SendQuote {
        payer: Account,
        sell: AssetId,
        buy: AssetId,
        input: u64,
        book_fee: Option<market::BookFee>,
    },
    StakingCustody {
        asset: AssetId,
    },
    RewardBuyInterval,
    SubnetBurn {
        asset: AssetId,
    },
    Netuid {
        asset: AssetId,
    },
    SubnetSymbol {
        netuid: u64,
    },
    Neurons {
        asset: AssetId,
    },
    WeightCommitments {
        asset: AssetId,
        validator: Account,
    },
    WeightsVersion {
        asset: AssetId,
    },
    NeuronMetrics {
        asset: AssetId,
    },
    UidLimits {
        asset: Option<AssetId>,
    },
    MinerEpochIncome {
        asset: AssetId,
        account: Account,
    },
    #[codec(index = 83)]
    GradePolicy {
        asset: AssetId,
    },
    #[codec(index = 84)]
    TimedGrade {
        asset: AssetId,
        operator: Account,
    },
    #[codec(index = 85)]
    CheckTimedGrade {
        asset: AssetId,
        operator: Account,
        hotkey: Account,
        uids: crate::epochs::WeightRow<u16>,
        values: crate::epochs::WeightRow<u16>,
        salt: crate::epochs::commit_reveal::Salt,
        version_key: u64,
    },
    #[codec(index = 80)]
    RosterPolicy {
        asset: AssetId,
    },
    #[codec(index = 90)]
    Mechanisms {
        asset: AssetId,
    },
    #[codec(index = 91)]
    MechanismEpoch {
        asset: AssetId,
        mechanism: u8,
    },
    #[codec(index = 92)]
    ChildKeys {
        asset: AssetId,
        operator: Account,
    },
    #[codec(index = 93)]
    MechanismCommitments {
        asset: AssetId,
        mechanism: u8,
        operator: Account,
    },
    #[codec(index = 94)]
    CheckMechanismRelay {
        asset: AssetId,
        mechanism: u8,
        operator: Account,
        data: crate::epochs::lane_grade::Preimage,
    },
    #[codec(index = 95)]
    ScoringStake {
        asset: AssetId,
    },
    #[codec(index = 96)]
    MechanismTerms {
        asset: AssetId,
        mechanism: u8,
    },
    #[codec(index = 97)]
    BookPage {asset: AssetId, side: market::Side, after: Option<(u64,u64)>, limit: u16},
    #[codec(index = 98)]
    OwnOrdersPage {asset: AssetId, account: Account, after: Option<u64>, limit: u16},
    #[cfg(feature = "key-migration-wire")]
    #[codec(index = 100)]
    CustodyOffer { asset: AssetId, role: crate::migration::Role },
    #[cfg(feature = "staking-payee-wire")]
    #[codec(index = 101)]
    StakePayee { account: Account },
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 102)]
    SubnetStartSchedule {netuid: u64},
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 103)]
    LastSubnetRegistration {owner: Account},
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 104)]
    SubnetRegistrationReceipt {owner: Account, nonce: u64},
    #[cfg(feature = "serving-wire")]
    #[codec(index = 105)]
    Serving {asset: AssetId, hotkey: Account},
    #[cfg(feature = "serving-wire")]
    #[codec(index = 106)]
    SubnetIdentity {netuid: u64},
    #[cfg(feature = "serving-wire")]
    #[codec(index = 107)]
    SubnetServingRateLimit {asset: AssetId},
    #[cfg(feature = "serving-wire")]
    #[codec(index = 108)]
    SubnetOwnerHotkey {netuid: u64},
    #[cfg(feature = "serving-wire")]
    #[codec(index = 109)]
    MechWeightDelegate {asset: AssetId, mechanism: u8, hotkey: Account},
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub enum Answer {
    Supply {
        pow: u64,
        pos: u64,
        burned: u64,
        bids: u64,
        service_sponsorship: u64,
        fee_grants: u64,
        unbonding: u64,
        next_registration: Option<u64>,
        fee: u64,
    },
    Account {
        free: u64,
        nonce: u64,
        stake: staking::Position,
    },
    Holding {
        balance: u64,
        registered_miner: bool,
    },
    Subnet {
        subnet: Box<subnets::Subnet>,
        round: Option<subnets::Round>,
        last_round: Option<subnets::RoundSettlement>,
        asks: u64,
        services: u64,
    },
    Subnets {
        ids: Vec<AssetId>,
        next_after: Option<AssetId>,
    },
    Receipt(Option<economy::Receipt>),
    Book(market::Book),
    FeeQuote(market::FeeQuote),
    PathQuote(market::PathQuote),
    Grant(Option<([u8; 32], u32)>),
    Offer(Option<services::Offer>),
    Purchase(Option<services::Purchase>),
    Maturity(Option<(Account, u64)>),
    Error(String),
    SubnetValidators(crate::delegation::ValidatorPage),
    SubnetPosition(crate::delegation::Position),
    SubnetEpoch(Option<crate::epochs::State>),
    RewardBuyPlan(Option<crate::reward_buy::Plan>),
    RewardDestination(Account),
    SendQuote(market::PathQuote),
    StakingCustody {
        subnet_staked: u64,
        silt_reserved_for_purchases: u64,
    },
    RewardBuyInterval(u32),
    SubnetBurn {
        issued: u64,
        burned: u64,
        circulating: u64,
        last_burn: u64,
    },
    Netuid(Option<u64>),
    SubnetSymbol(Option<AssetId>),
    Neurons(Option<Vec<crate::epochs::discovery::Neuron>>),
    WeightCommitments {
        policy: crate::epochs::commit_reveal::PolicyState,
        commits: crate::epochs::commit_reveal::Commits,
    },
    WeightsVersion(crate::epochs::weights_version::VersionPolicy),
    NeuronMetrics(Option<crate::epochs::discovery::MetricRows>),
    UidLimits {
        yuma: crate::epochs::UidLimits,
        null: crate::epochs::UidLimits,
        current: Option<crate::epochs::UidLimits>,
    },
    MinerEpochIncome(Option<crate::epochs::miner_income::Income>),
    #[codec(index = 83)]
    GradePolicy(Option<crate::epochs::grade_policy::GradePolicy>),
    #[codec(index = 84)]
    TimedGrade(Option<crate::epochs::timed_grades::Envelope>),
    #[codec(index = 85)]
    CheckTimedGrade(Option<String>),
    #[codec(index = 80)]
    RosterPolicy(Option<crate::epochs::roster::Policy>),
    #[codec(index = 90)]
    Mechanisms(crate::epochs::mechanisms::Policy),
    #[codec(index = 91)]
    MechanismEpoch(Option<crate::epochs::State>),
    #[codec(index = 92)]
    ChildKeys {
        active: crate::epochs::children::Family,
        pending: Option<crate::epochs::children::Family>,
    },
    #[codec(index = 93)]
    MechanismCommitments {
        policy: crate::epochs::commit_reveal::PolicyState,
        commits: crate::epochs::commit_reveal::Commits,
        envelope: Option<crate::epochs::timed_grades::Envelope>,
    },
    #[codec(index = 95)]
    ScoringStake(Option<Vec<u64>>),
    #[codec(index = 96)]
    MechanismTerms(Option<crate::epochs::mechanisms::Terms>),
    #[codec(index = 97)]
    BookPage(market::BookPage),
    #[codec(index = 98)]
    OwnOrdersPage(market::OwnOrdersPage),
    #[cfg(feature = "key-migration-wire")]
    #[codec(index = 100)]
    CustodyOffer(Option<crate::migration::Offer>),
    #[cfg(feature = "staking-payee-wire")]
    #[codec(index = 101)]
    StakePayee(staking::payee::Destination),
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 102)]
    SubnetStartSchedule(Option<subnets::lifecycle::StartSchedule>),
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 103)]
    LastSubnetRegistration(Option<subnets::lifecycle::Registration>),
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 104)]
    SubnetRegistrationReceipt(Option<subnets::lifecycle::Registration>),
    #[cfg(feature = "serving-wire")]
    #[codec(index = 105)]
    Serving(Option<crate::epochs::serving::View>),
    #[cfg(feature = "serving-wire")]
    #[codec(index = 106)]
    SubnetIdentity(Option<subnets::identity::Identity>),
    #[cfg(feature = "serving-wire")]
    #[codec(index = 107)]
    SubnetServingRateLimit(Option<u64>),
    #[cfg(feature = "serving-wire")]
    #[codec(index = 108)]
    SubnetOwnerHotkey(Option<crate::epochs::owner_hotkey::View>),
    #[cfg(feature = "serving-wire")]
    #[codec(index = 109)]
    MechWeightDelegate(Option<Account>),
}

fn preview_relay(call: crate::epochs::EpochCall) -> Answer {
    let result = frame_support::storage::transactional::with_transaction_opaque_err(|| {
        let height = frame_system::Pallet::<Runtime>::block_number();
        sp_runtime::TransactionOutcome::Rollback(crate::epochs::dispatch(&[0; 32], height, &call))
    })
    .unwrap_or_else(|_| Err(String::from("cannot preview timed grade")));
    Answer::CheckTimedGrade(result.err())
}

pub fn execute(query: Query) -> Answer {
    match query {
        #[cfg(feature = "serving-v36")]
        Query::MechWeightDelegate {asset, mechanism, hotkey} =>
            Answer::MechWeightDelegate(crate::epochs::weight_delegates::get(&asset, mechanism, &hotkey)),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        Query::MechWeightDelegate {..} => Answer::Error("weight delegate lookup requires runtime v36".into()),
        #[cfg(feature = "serving-v36")]
        Query::SubnetOwnerHotkey {netuid} => Answer::SubnetOwnerHotkey(crate::epochs::owner_hotkey::read(netuid)),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        Query::SubnetOwnerHotkey {..} => Answer::Error("owner hotkey lookup requires runtime v36".into()),
        #[cfg(feature = "serving-v36")]
        Query::SubnetServingRateLimit {asset} =>
            Answer::SubnetServingRateLimit(crate::epochs::serving::subnet_limit(&asset)),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        Query::SubnetServingRateLimit {..} => Answer::Error("subnet serving rate requires runtime v36".into()),
        #[cfg(feature = "serving-v36")]
        Query::SubnetIdentity {netuid} => Answer::SubnetIdentity(subnets::identity::read(netuid)),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        Query::SubnetIdentity {..} => Answer::Error("subnet identity requires runtime v36".into()),
        #[cfg(feature = "serving-v36")]
        Query::Serving {asset, hotkey} => Answer::Serving(crate::epochs::serving::read(&asset, &hotkey)),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        Query::Serving {..} => Answer::Error("endpoint details require runtime v36".into()),
        #[cfg(feature = "subnet-start-v35")]
        Query::SubnetStartSchedule {netuid} => Answer::SubnetStartSchedule(subnets::lifecycle::schedule(netuid, frame_system::Pallet::<Runtime>::block_number())),
        #[cfg(feature = "subnet-start-v35")]
        Query::LastSubnetRegistration {owner} => Answer::LastSubnetRegistration(subnets::lifecycle::last_registration(&owner)),
        #[cfg(feature = "subnet-start-v35")]
        Query::SubnetRegistrationReceipt {owner, nonce} => Answer::SubnetRegistrationReceipt(subnets::lifecycle::registration_receipt(&owner, nonce)),
        #[cfg(all(feature = "subnet-start-wire", not(feature = "subnet-start-v35")))]
        Query::SubnetStartSchedule {..} | Query::LastSubnetRegistration {..} | Query::SubnetRegistrationReceipt {..} =>
            Answer::Error("owner network activation requires runtime v35".into()),
        #[cfg(feature = "staking-payee-v34")]
        Query::StakePayee { account } => Answer::StakePayee(staking::payee::get(&account)),
        #[cfg(all(feature = "staking-payee-wire", not(feature = "staking-payee-v34")))]
        Query::StakePayee { .. } => Answer::Error("staking reward destinations are unavailable on this runtime".into()),
        #[cfg(feature = "key-migration-wire")]
        Query::CustodyOffer { asset, role } => Answer::CustodyOffer(crate::migration::offer(&asset, &role)),
        Query::BookPage { asset, side, after, limit } => market::page(&asset,side,after,limit).map(Answer::BookPage).unwrap_or_else(Answer::Error),
        Query::OwnOrdersPage { asset,account,after,limit } => market::owned(&asset,&account,after,limit).map(Answer::OwnOrdersPage).unwrap_or_else(Answer::Error),
        Query::MechanismTerms { asset, mechanism } => {
            Answer::MechanismTerms(crate::epochs::mechanisms::terms(&asset, mechanism))
        }
        Query::ScoringStake { asset } => Answer::ScoringStake(crate::epochs::scoring_stake(&asset)),
        Query::MechanismCommitments {
            asset,
            mechanism,
            operator,
        } => {
            if mechanism >= crate::epochs::mechanisms::count(&asset) {
                return Answer::Error("inactive mechanism".into());
            }
            let key = crate::epochs::lane_grade::queue_id(
                &crate::epochs::operator_for(&asset, &operator),
                mechanism,
            );
            Answer::MechanismCommitments {
                policy: crate::epochs::commit_reveal::policy(&asset),
                commits: crate::epochs::commit_reveal::commits(&asset, &key),
                envelope: crate::epochs::timed_grades::current(&asset, &key),
            }
        }
        Query::CheckMechanismRelay {
            asset,
            mechanism,
            operator,
            data,
        } => preview_relay(crate::epochs::EpochCall::MechanismGrade {
            asset,
            mechanism,
            grade: crate::epochs::lane_grade::Grade::Relay { operator, data },
        }),
        Query::CheckTimedGrade {
            asset,
            operator,
            hotkey,
            uids,
            values,
            salt,
            version_key,
        } => preview_relay(crate::epochs::EpochCall::RelayTimedWeights {
            asset,
            operator,
            hotkey,
            uids,
            values,
            salt,
            version_key,
        }),
        Query::Mechanisms { asset } => Answer::Mechanisms(crate::epochs::mechanisms::get(&asset)),
        Query::MechanismEpoch { asset, mechanism } => {
            Answer::MechanismEpoch(crate::epochs::mechanisms::view(&asset, mechanism))
        }
        Query::ChildKeys { asset, operator } => {
            let (active, pending) = crate::epochs::children::family(&asset, &operator);
            Answer::ChildKeys { active, pending }
        }
        Query::GradePolicy { asset } => {
            Answer::GradePolicy(crate::epochs::grade_policy::active_subnet(&asset))
        }
        Query::TimedGrade { asset, operator } => {
            Answer::TimedGrade(crate::epochs::timed_grades::current(&asset, &operator))
        }
        Query::RosterPolicy { asset } => Answer::RosterPolicy(
            crate::epochs::state(&asset).map(|_| crate::epochs::roster::get(&asset)),
        ),
        Query::MinerEpochIncome { asset, account } => {
            Answer::MinerEpochIncome(crate::epochs::miner_income::read(&asset, &account))
        }
        Query::UidLimits { asset } => Answer::UidLimits {
            yuma: crate::epochs::Mode::Yuma.uid_limits(),
            null: crate::epochs::Mode::Null.uid_limits(),
            current: asset.and_then(|id| {
                let s = crate::epochs::state(&id)?;
                let roster = crate::epochs::roster::limit(&id, &s);
                Some(crate::epochs::UidLimits {
                    roster,
                    permits: roster,
                    weight_targets: roster + 1,
                })
            }),
        },
        Query::NeuronMetrics { asset } => {
            Answer::NeuronMetrics(crate::epochs::discovery::metrics(&asset))
        }
        Query::WeightsVersion { asset } => {
            Answer::WeightsVersion(crate::epochs::weights_version::get(&asset))
        }
        Query::WeightCommitments { asset, validator } => Answer::WeightCommitments {
            policy: crate::epochs::commit_reveal::policy(&asset),
            commits: crate::epochs::commit_reveal::commits(
                &asset,
                &crate::epochs::operator_for(&asset, &validator),
            ),
        },
        Query::Netuid { asset } => Answer::Netuid(subnets::Netuids::get(asset)),
        Query::SubnetSymbol { netuid } => Answer::SubnetSymbol(subnets::Symbols::get(netuid)),
        Query::Neurons { asset } => Answer::Neurons(crate::epochs::discovery::neurons(&asset)),
        Query::SubnetBurn { asset } => {
            let Some(net) = subnets::get(&asset) else {
                return Answer::Error("unknown subnet".into());
            };
            let burned = subnets::Burned::get(&asset);
            let Some(circulating) = net.issued.checked_sub(burned) else {
                return Answer::Error("burn exceeds subnet issuance".into());
            };
            Answer::SubnetBurn {
                issued: net.issued,
                burned,
                circulating,
                last_burn: crate::epochs::LastBurn::get(&asset),
            }
        }
        Query::RewardBuyInterval => Answer::RewardBuyInterval(crate::reward_buy::INTERVAL_BLOCKS),
        Query::StakingCustody { asset } => {
            if !subnets::exists(&asset) {
                return Answer::Error("unknown subnet".into());
            }
            Answer::StakingCustody {
                subnet_staked: crate::delegation::token_escrow(&asset),
                silt_reserved_for_purchases: crate::reward_buy::native_escrow(),
            }
        }
        Query::SubnetValidators {
            asset,
            after,
            limit,
        } => crate::delegation::validators(&asset, after.as_ref(), limit)
            .map(Answer::SubnetValidators)
            .unwrap_or_else(Answer::Error),
        Query::SubnetPosition {
            asset,
            holder,
            validator,
        } => Answer::SubnetPosition(crate::delegation::position(&asset, &holder, &validator)),
        Query::SubnetEpoch { asset } => Answer::SubnetEpoch(crate::epochs::state(&asset)),
        Query::RewardBuyPlan { account } => {
            Answer::RewardBuyPlan(crate::reward_buy::plan(&account))
        }
        Query::RewardDestination { asset, account } => {
            Answer::RewardDestination(crate::delegation::reward_destination(&asset, &account))
        }
        Query::Supply => Answer::Supply {
            pow: crate::PowIssued::<Runtime>::get(),
            pos: crate::PosIssued::<Runtime>::get(),
            burned: crate::NativeBurned::<Runtime>::get(),
            bids: market::native_escrow(),
            service_sponsorship: services::native_escrow(),
            fee_grants: economy::sponsor_escrow(),
            unbonding: staking::unbonding_total(),
            fee: crate::BASE_FEE,
            next_registration: crate::System::block_number()
                .checked_add(1)
                .and_then(|h| subnets::registration_price(h).ok()),
        },
        Query::Account { account } => Answer::Account {
            free: crate::Free::<Runtime>::get(account),
            nonce: crate::NextNonce::<Runtime>::get(account),
            stake: staking::position(&account),
        },
        Query::Holding { asset, account } => {
            if !subnets::exists(&asset) {
                return Answer::Error("unknown subnet".into());
            }
            Answer::Holding {
                balance: subnets::balance(&asset, &account),
                registered_miner: subnets::admitted(&asset, &account)
                    || crate::epochs::enrolled(&asset, &account),
            }
        }
        Query::Subnet { asset } => match subnets::get(&asset) {
            Some(net) => Answer::Subnet {
                subnet: Box::new(net),
                round: subnets::round(&asset),
                last_round: subnets::last_round(&asset),
                asks: market::token_escrow(&asset),
                services: services::token_escrow(&asset),
            },
            None => Answer::Error("unknown subnet".into()),
        },
        Query::Subnets { after, limit } => match subnets::page(after.as_ref(), limit) {
            Ok(p) => Answer::Subnets {
                ids: p.ids,
                next_after: p.next_after,
            },
            Err(e) => Answer::Error(e),
        },
        Query::Receipt { tx } => {
            Answer::Receipt(economy::receipts().into_iter().find(|r| r.tx == tx))
        }
        Query::Book { asset } => market::book(&asset)
            .map(Answer::Book)
            .unwrap_or_else(Answer::Error),
        Query::FeeQuote {
            asset,
            payer,
            min_price,
        } => market::quote_book_fee(&payer, &asset, min_price, crate::BASE_FEE)
            .map(Answer::FeeQuote)
            .unwrap_or_else(Answer::Error),
        Query::PathQuote { .. } | Query::SendQuote { .. } => {
            let (payer, sell, buy, amount, book_fee, exact_send) = match query {
                Query::PathQuote {
                    payer,
                    sell,
                    buy,
                    min_output,
                    book_fee,
                } => (payer, sell, buy, min_output, book_fee, false),
                Query::SendQuote {
                    payer,
                    sell,
                    buy,
                    input,
                    book_fee,
                } => (payer, sell, buy, input, book_fee, true),
                _ => unreachable!(),
            };
            // The fee sale may use the same bids as the payment. Quote both legs
            // against the same state and discard every speculative storage write.
            let quote = || {
                if let Some(limits) = book_fee {
                    let next = crate::System::block_number()
                        .checked_add(1)
                        .ok_or("height exhausted")?;
                    market::charge_book_fee(&payer, next, &limits, crate::BASE_FEE)?;
                }
                if exact_send {
                    market::quote_send(&payer, &sell, &buy, amount)
                } else {
                    market::quote_path(&payer, &sell, &buy, amount)
                }
            };
            frame_support::storage::transactional::with_transaction_opaque_err(|| {
                sp_runtime::TransactionOutcome::Rollback(quote())
            })
            .unwrap_or_else(|_| Err("fee quote overlay unavailable".into()))
            .map(if exact_send {
                Answer::SendQuote
            } else {
                Answer::PathQuote
            })
            .unwrap_or_else(Answer::Error)
        }
        Query::Grant {
            sponsor,
            worker,
            nonce,
        } => Answer::Grant(economy::grant_terms(sponsor, worker, nonce)),
        Query::Offer { id } => Answer::Offer(services::offer(&id)),
        Query::Purchase { id } => Answer::Purchase(services::purchase(&id)),
        Query::Maturity { height } => Answer::Maturity(crate::Immature::<Runtime>::get(height)),
    }
}
