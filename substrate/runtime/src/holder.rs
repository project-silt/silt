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
}

pub fn execute(query: Query) -> Answer {
    match query {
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
                registered_miner: subnets::admitted(&asset, &account),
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
        Query::PathQuote {
            payer,
            sell,
            buy,
            min_output,
            book_fee,
        } => {
            // The fee sale may use the same bids as the payment. Quote both legs
            // against the same state and discard every speculative storage write.
            let quote = || {
                if let Some(limits) = book_fee {
                    let next = crate::System::block_number()
                        .checked_add(1)
                        .ok_or("height exhausted")?;
                    market::charge_book_fee(&payer, next, &limits, crate::BASE_FEE)?;
                }
                market::quote_path(&payer, &sell, &buy, min_output)
            };
            frame_support::storage::transactional::with_transaction_opaque_err(|| {
                sp_runtime::TransactionOutcome::Rollback(quote())
            })
            .unwrap_or_else(|_| Err("fee quote overlay unavailable".into()))
            .map(Answer::PathQuote)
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
