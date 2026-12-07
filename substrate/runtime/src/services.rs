//! Signed purchases, proof of delivery and refunds in a subnet's own grains.
use crate::{
    add_balance, debit_free,
    subnets::{self, AssetId},
    Account, NextNonce, Runtime, BASE_FEE,
};
use alloc::{string::String, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::pallet_prelude::*;
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use silt_consensus::Vote;

pub type Id = [u8; 32];
/// SHA-384 content commitment, exactly 48 bytes when admitted.
pub type Commitment = BoundedVec<u8, ConstU32<48>>;
pub type Endpoint = BoundedVec<u8, ConstU32<256>>;

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum ServiceCall {
    Publish {
        asset: AssetId,
        terms: Commitment,
        endpoint: Endpoint,
        price: u64,
        window: u32,
        sponsorship: u64,
    },
    Close {
        offer: Id,
    },
    Buy {
        offer: Id,
        request: Commitment,
        max_price: u64,
        valid_until: u32,
    },
    Deliver {
        order: Id,
        result: Commitment,
        buyer_acceptance: Vote,
    },
    Refund {
        order: Id,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Offer {
    pub provider: Account,
    pub asset: AssetId,
    pub terms: Commitment,
    pub endpoint: Endpoint,
    pub price: u64,
    pub window: u32,
    pub sponsorship: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Purchase {
    pub offer: Id,
    pub provider: Account,
    pub buyer: Account,
    pub asset: AssetId,
    pub price: u64,
    pub request: Commitment,
    pub deadline: u32,
    pub refund_fee: u64,
}
#[frame_support::storage_alias(verbatim)]
type Offers = StorageMap<SiltServices, Blake2_128Concat, Id, Offer>;
#[frame_support::storage_alias(verbatim)]
type Purchases = StorageMap<SiltServices, Blake2_128Concat, Id, Purchase>;
#[frame_support::storage_alias(verbatim)]
type Sponsors = StorageValue<SiltServices, u64, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type Escrow = StorageMap<SiltServices, Blake2_128Concat, AssetId, u64, ValueQuery>;

pub fn native_escrow() -> u64 {
    Sponsors::get()
}
pub fn token_escrow(asset: &AssetId) -> u64 {
    Escrow::get(asset)
}
pub fn offers() -> Vec<(Id, Offer)> {
    Offers::iter().collect()
}
pub fn offer(id: &Id) -> Option<Offer> {
    Offers::get(id)
}
pub fn purchase(id: &Id) -> Option<Purchase> {
    Purchases::get(id)
}
pub fn orders() -> Vec<(Id, Purchase)> {
    Purchases::iter().collect()
}

pub fn object_id(genesis: &Id, actor: &Account, nonce: u64, purchase: bool) -> Id {
    sp_io::hashing::blake2_256(&(b"silt-service-v1", genesis, actor, nonce, purchase).encode())
}
pub fn acceptance(order: &Id, result: &Commitment) -> Vec<u8> {
    (b"silt-delivery-v1", order, result).encode()
}
pub fn provider_attestation(order: &Id, result: &Commitment) -> Vec<u8> {
    (b"silt-provider-v1", order, result).encode()
}
fn release(amount: u64) -> Result<(), String> {
    Sponsors::try_mutate(|n| {
        *n = n.checked_sub(amount).ok_or("sponsor custody mismatch")?;
        Ok(())
    })
}

pub(crate) fn dispatch(
    actor: &Account,
    genesis: &Id,
    height: u32,
    call: &ServiceCall,
    sponsored: bool,
) -> Result<(), String> {
    match call {
        ServiceCall::Publish {
            asset,
            terms,
            endpoint,
            price,
            window,
            sponsorship,
        } => {
            if !subnets::exists(asset)
                || terms.len() != 48
                || endpoint.is_empty()
                || *price == 0
                || !(1..=4096).contains(window)
            {
                return Err("invalid service terms".into());
            }
            let id = object_id(genesis, actor, NextNonce::<Runtime>::get(actor), false);
            if Offers::contains_key(id) {
                return Err("service already exists".into());
            }
            debit_free(actor, *sponsorship)?;
            Sponsors::try_mutate(|n| {
                *n = n
                    .checked_add(*sponsorship)
                    .ok_or("service budget overflow")?;
                Ok::<_, String>(())
            })?;
            Offers::insert(
                id,
                Offer {
                    provider: *actor,
                    asset: asset.clone(),
                    terms: terms.clone(),
                    endpoint: endpoint.clone(),
                    price: *price,
                    window: *window,
                    sponsorship: *sponsorship,
                },
            );
        }
        ServiceCall::Close { offer } => {
            let sale = Offers::get(offer)
                .filter(|sale| sale.provider == *actor)
                .ok_or("unknown or unauthorized offer")?;
            release(sale.sponsorship)?;
            add_balance(actor, sale.sponsorship)?;
            Offers::remove(offer);
        }
        ServiceCall::Buy {
            offer,
            request,
            max_price,
            valid_until,
        } => {
            let mut sale = Offers::get(offer).ok_or("unknown service offer")?;
            if height > *valid_until
                || sale.price > *max_price
                || request.len() != 48
                || *actor == sale.provider
            {
                return Err("invalid purchase terms".into());
            }
            let deadline = height
                .checked_add(sale.window)
                .ok_or("service expiry overflow")?;
            let id = object_id(genesis, actor, NextNonce::<Runtime>::get(actor), true);
            if Purchases::contains_key(id) {
                return Err("duplicate purchase".into());
            }
            let reserve = if sponsored { BASE_FEE } else { 0 };
            if sponsored {
                sale.sponsorship = sale
                    .sponsorship
                    .checked_sub(2 * BASE_FEE)
                    .ok_or("insufficient service sponsorship")?;
                release(BASE_FEE)?;
                Offers::insert(offer, &sale);
            }
            subnets::debit(&sale.asset, actor, sale.price)?;
            Escrow::try_mutate(&sale.asset, |n| {
                *n = n.checked_add(sale.price).ok_or("service escrow overflow")?;
                Ok::<_, String>(())
            })?;
            Purchases::insert(
                id,
                Purchase {
                    offer: *offer,
                    provider: sale.provider,
                    buyer: *actor,
                    asset: sale.asset,
                    price: sale.price,
                    request: request.clone(),
                    deadline,
                    refund_fee: reserve,
                },
            );
        }
        ServiceCall::Deliver {
            order,
            result,
            buyer_acceptance,
        } => {
            let p = Purchases::get(order).ok_or("unknown purchase")?;
            if p.provider != *actor
                || result.len() != 48
                || height > p.deadline
                || crate::account_auth::verify(genesis, &acceptance(order, result), buyer_acceptance)? != p.buyer
            {
                return Err("invalid service acceptance".into());
            }
            settle(order, &p, &p.provider, false)?;
        }
        ServiceCall::Refund { order } => {
            let p = Purchases::get(order).ok_or("unknown purchase")?;
            #[cfg(not(feature = "private-fee-v38"))]
            if sponsored && p.refund_fee != BASE_FEE {
                return Err("refund unavailable".into());
            }
            if p.buyer != *actor || height <= p.deadline || (sponsored && p.refund_fee < BASE_FEE)
            {
                return Err("refund unavailable".into());
            }
            settle(order, &p, &p.buyer, sponsored)?;
        }
    }
    Ok(())
}

fn settle(id: &Id, p: &Purchase, payee: &Account, use_reserve: bool) -> Result<(), String> {
    subnets::credit(&p.asset, payee, p.price)?;
    Escrow::try_mutate_exists(&p.asset, |value| {
        let amount = value
            .unwrap_or_default()
            .checked_sub(p.price)
            .ok_or("service token custody mismatch")?;
        *value = (amount != 0).then_some(amount);
        Ok::<_, String>(())
    })?;
    if p.refund_fee != 0 {
        release(p.refund_fee)?;
        // Sponsored refunds use today's fee from the original reservation; unused
        // collateral always belongs to the provider, including after a fee reduction.
        let charged = if use_reserve { BASE_FEE } else { 0 };
        let change = p.refund_fee.checked_sub(charged).ok_or("refund reservation is underfunded")?;
        if change > 0 {
            add_balance(&p.provider, change)?;
        }
    }
    Purchases::remove(id);
    Ok(())
}

#[cfg(test)]
mod tests;
