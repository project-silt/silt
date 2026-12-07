use super::*;

/// Sell every signed source lot and deliver the maximum whole destination lots
/// the proceeds buy. Any sub-lot SILT change belongs to the payer.
fn send_route(actor: &Account, sell: &AssetId, buy: &AssetId, input: u64) -> Result<Route> {
    let input_lot = subnets::lot_size(sell)?;
    let output_lot = subnets::lot_size(buy)?;
    if sell == buy || input == 0 || input % input_lot != 0 {
        return Err("strict send requires distinct assets and positive whole source lots".into());
    }
    let mut remaining = input;
    let mut proceeds = 0u64;
    let mut bids = Vec::new();
    let mut bid_makers = Vec::new();
    let exhausted = scan_leg(sell, Side::Buy, |maker| {
        if maker.owner == *actor {
            return Ok(true);
        }
        if bids.len() == MAX_MAKERS_PER_LEG {
            return Err(MATCH_LIMIT.into());
        }
        let quantity = remaining.min(maker.remaining);
        proceeds = proceeds
            .checked_add(value(quantity, maker.price, input_lot)?)
            .ok_or("route proceeds overflow")?;
        bid_makers.push(maker.clone());
        bids.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
        remaining -= quantity;
        Ok(remaining != 0)
    })?;
    if remaining != 0 {
        return Err(if exhausted {
            SCAN_LIMIT
        } else {
            "insufficient funded bids for entire source amount"
        }
        .into());
    }
    let mut output = 0u64;
    let mut asks = Vec::new();
    let mut change_is_dust = false;
    let mut ask_makers = Vec::new();
    let exhausted = scan_leg(buy, Side::Sell, |maker| {
        if maker.owner == *actor {
            return Ok(true);
        }
        let lots = (proceeds / maker.price).min(maker.remaining / output_lot);
        if lots == 0 {
            change_is_dust = true;
            return Ok(false);
        }
        if asks.len() == MAX_MAKERS_PER_LEG {
            return Err(MATCH_LIMIT.into());
        }
        let quantity = lots * output_lot;
        proceeds -= lots * maker.price;
        output = output
            .checked_add(quantity)
            .ok_or("route output overflow")?;
        ask_makers.push(maker.clone());
        asks.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
        if proceeds < maker.price {
            change_is_dust = true;
            return Ok(false);
        }
        Ok(true)
    })?;
    if output == 0 || !change_is_dust {
        return Err(if exhausted {
            SCAN_LIMIT
        } else {
            "insufficient funded asks for strict send"
        }
        .into());
    }
    Ok(Route {
        bid_makers,
        ask_makers,
        quote: PathQuote {
            sell: sell.clone(),
            buy: buy.clone(),
            input,
            output,
            native_change: proceeds,
            output_change: 0,
            bids,
            asks,
        },
    })
}

pub fn quote_send(actor: &Account, sell: &AssetId, buy: &AssetId, input: u64) -> Result<PathQuote> {
    send_route(actor, sell, buy, input).map(|plan| plan.quote)
}

pub(super) fn path_send(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    recipient: &Account,
    input: u64,
    min_output: u64,
) -> Result<()> {
    let plan = send_route(actor, sell, buy, input)?;
    if min_output == 0 || plan.quote.output < min_output {
        return Err("strict send minimum output unavailable".into());
    }
    settle_route(actor, recipient, plan)
}
