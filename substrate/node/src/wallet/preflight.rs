use super::{address, Result};
use serde_json::{json, Value};
use silt_runtime::{
    market::{self, MarketCall},
    services::{self, ServiceCall},
    Account, Action, EconomicCall, FeePayment, Runtime, BASE_FEE,
};

fn ticker(asset: &[u8]) -> Result<&str> {
    std::str::from_utf8(asset).map_err(|_| "invalid asset ticker".into())
}
fn units(grains: u64) -> String {
    format!("{}.{:09}", grains / 1_000_000_000, grains % 1_000_000_000)
}

// Chain::read_economy supplies a fresh disposable overlay. Consuming the fee
// here lets a routed payment see only the bids available after its fee sale.
pub(crate) fn describe(
    genesis: [u8; 32],
    height: u32,
    actor: Account,
    action: &Action,
) -> Result<Value> {
    let next = height.checked_add(1).ok_or("block height exhausted")?;
    let paid = match action {
        Action::Paid { fee, call } => Some((fee, call)),
        _ => None,
    };
    let mut fee = json!({"asset":"SILT","fee_grains":BASE_FEE,"fee_tokens":units(BASE_FEE),"payer":address(actor)});
    match paid.map(|(f, _)| f).unwrap_or(&FeePayment::Native) {
        FeePayment::StakedBook { .. } => {
            return Err("paying from subnet stake requires the SDK v11 wallet and runtime".into());
        }
        FeePayment::Book(limits) => {
            let q = market::charge_book_fee(&actor, next, limits, BASE_FEE)?;
            fee = json!({"kind":"book","asset":ticker(&limits.asset)?,"grains_per_unit":1_000_000_000u64,
                "fee_silt_grains":BASE_FEE,"signed_min_silt_grains_per_lot":limits.min_price,
                "signed_max_token_grains":limits.max_tokens,"signed_max_silt_change_grains":limits.max_change,
                "valid_until":limits.valid_until,"expected_token_grains":q.tokens_sold,"expected_tokens":units(q.tokens_sold),
                "expected_silt_change_grains":q.native_change,"lot_token_grains":q.lot_size,"fills":q.fills});
        }
        FeePayment::Native => {
            if silt_runtime::pallet::Free::<Runtime>::get(actor) < BASE_FEE {
                return Err("insufficient SILT for chain fee".into());
            }
            fee["kind"] = json!("native");
        }
        FeePayment::Service => {
            match paid.map(|(_, c)| c) {
                Some(EconomicCall::Service(ServiceCall::Buy { offer, .. }))
                    if services::offer(offer).is_some_and(|o| o.sponsorship >= 2 * BASE_FEE) => {}
                Some(EconomicCall::Service(ServiceCall::Refund { order }))
                    if services::purchase(order).is_some_and(|p| {
                        p.buyer == actor && next > p.deadline && p.refund_fee == BASE_FEE
                    }) => {}
                _ => return Err("service fee sponsorship unavailable".into()),
            }
            fee["kind"] = json!("service sponsorship");
            fee["payer"] = json!("provider");
            fee["buyer_fee_grains"] = json!(0);
        }
        FeePayment::Grant { sponsor } => {
            let call = paid
                .map(|(_, call)| call)
                .ok_or("grant requires an economic call")?;
            fee["valid_until"] = json!(silt_runtime::economy::grant_deadline(
                sponsor,
                &actor,
                silt_runtime::pallet::NextNonce::<Runtime>::get(actor),
                call,
                next
            )?);
            fee["kind"] = json!("signed fee grant");
            fee["payer"] = json!(address(*sponsor));
        }
    }
    let payment = match paid.map(|(_, c)| c) {
        Some(EconomicCall::Market(MarketCall::PathPay {
            sell,
            buy,
            recipient,
            max_input,
            min_output,
            valid_until,
        })) => {
            if *valid_until < next {
                return Err("path limits expired".into());
            }
            let q = market::quote_path(&actor, sell, buy, *min_output)?;
            if q.input > *max_input || silt_runtime::subnets::balance(sell, &actor) < q.input {
                return Err("route exceeds balance or signed input".into());
            }
            json!({"kind":"path","sell":ticker(sell)?,"buy":ticker(buy)?,"recipient":address(*recipient),
                "signed_max_input_grains":max_input,"signed_min_output_grains":min_output,"valid_until":valid_until,
                "expected_input_grains":q.input,"delivered_grains":q.output,"expected_silt_change_grains":q.native_change,
                "expected_output_change_grains":q.output_change,"bid_fills":q.bids,"ask_fills":q.asks})
        }
        Some(EconomicCall::Service(ServiceCall::Buy {
            offer,
            max_price,
            valid_until,
            ..
        })) => {
            let o = services::offer(offer).ok_or("unknown service offer")?;
            if next > *valid_until
                || o.price > *max_price
                || actor == o.provider
                || silt_runtime::subnets::balance(&o.asset, &actor) < o.price
            {
                return Err("service purchase exceeds signed terms or balance".into());
            }
            json!({"kind":"service invoice","asset":ticker(&o.asset)?,"price_grains":o.price,"price_tokens":units(o.price),
                "signed_max_grains":max_price,"valid_until":valid_until,"expected_change_grains":0,"provider":address(o.provider)})
        }
        _ => Value::Null,
    };
    Ok(
        json!({"genesis":hex::encode(genesis),"finalized_height":height,"quoted_for":next,
        "account":address(actor),"nonce":silt_runtime::pallet::NextNonce::<Runtime>::get(actor),
        "grains_per_unit":1_000_000_000u64,"fee":fee,"payment":payment,"action":action}),
    )
}
