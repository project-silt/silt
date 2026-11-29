//! Fully funded SILT/subnet order books. Prices are SILT grains per market lot.
use crate::subnets::{self, AssetId};
use crate::{add_balance, debit_free, Account};
use alloc::{string::String, vec::Vec};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{
    pallet_prelude::{Blake2_128Concat, ConstU32, ValueQuery},
    storage::transactional::with_transaction_opaque_err,
    BoundedVec,
};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sp_runtime::TransactionOutcome;

type Result<T> = core::result::Result<T, String>;
type Orders = BoundedVec<Order, ConstU32<256>>;

#[derive(
    Clone,
    Copy,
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
pub enum Side {
    Buy,
    Sell,
}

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
pub enum MarketCall {
    Place {
        asset: AssetId,
        side: Side,
        quantity: u64,
        price: u64,
    },
    Cancel {
        asset: AssetId,
        id: u64,
    },
    /// Deliver min_output grains exactly. Lot surplus on either leg belongs to the payer.
    PathPay {
        sell: AssetId,
        buy: AssetId,
        recipient: Account,
        max_input: u64,
        min_output: u64,
        valid_until: u32,
    },
}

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
pub struct BookFee {
    pub asset: AssetId,
    pub min_price: u64,
    pub max_tokens: u64,
    pub max_change: Option<u64>,
    pub valid_until: u32,
}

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
pub struct Order {
    pub id: u64,
    pub owner: Account,
    pub price: u64,
    pub remaining: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Book {
    pub last_id: u64,
    pub bids: Orders,
    pub asks: Orders,
}

#[frame_support::storage_alias(verbatim)]
type Books = StorageMap<SiltMarket, Blake2_128Concat, AssetId, Book, ValueQuery>;
#[frame_support::storage_alias(verbatim)]
type NativeEscrow = StorageValue<SiltMarket, u64, ValueQuery>;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Fill {
    pub maker_id: u64,
    pub price: u64,
    pub quantity: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct FeeQuote {
    pub asset: AssetId,
    pub lot_size: u64,
    pub native_fee: u64,
    pub tokens_sold: u64,
    pub native_proceeds: u64,
    pub native_change: u64,
    pub fills: Vec<Fill>,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct PathQuote {
    pub sell: AssetId,
    pub buy: AssetId,
    pub input: u64,
    pub output: u64,
    pub native_change: u64,
    pub output_change: u64,
    pub bids: Vec<Fill>,
    pub asks: Vec<Fill>,
}

pub fn book(asset: &AssetId) -> Result<Book> {
    subnets::lot_size(asset)?;
    Ok(Books::get(asset))
}

pub fn native_escrow() -> u64 {
    NativeEscrow::get()
}

pub fn token_escrow(asset: &AssetId) -> u64 {
    // All asks were debited from this asset's capped supply.
    Books::get(asset)
        .asks
        .iter()
        .map(|order| order.remaining)
        .sum()
}

/// Replay-time structural check. Matching and fee settlement visit only the
/// markets referenced in the transaction.
pub fn audit_book(asset: &AssetId) -> Result<()> {
    let lot = subnets::lot_size(asset)?;
    let book = Books::get(asset);
    let mut ids = alloc::collections::BTreeSet::new();
    for (side, rows) in [(Side::Buy, &book.bids), (Side::Sell, &book.asks)] {
        for row in rows {
            value(row.remaining, row.price, lot)?;
            if row.id == 0 || row.id > book.last_id || !ids.insert(row.id) {
                return Err("invalid maker sequence".into());
            }
        }
        for adjacent in rows.windows(2) {
            let (a, b) = (&adjacent[0], &adjacent[1]);
            let better = match side {
                Side::Buy => a.price > b.price,
                Side::Sell => a.price < b.price,
            };
            if !(better || (a.price == b.price && a.id < b.id)) {
                return Err("makers violate price/time priority".into());
            }
        }
    }
    if let (Some(bid), Some(ask)) = (book.bids.first(), book.asks.first()) {
        if bid.price >= ask.price {
            return Err("unmatched crossed prices".into());
        }
    }
    Ok(())
}

/// Full-history tooling may independently recompute custody across all markets.
/// This intentionally stays outside the block dispatch path.
pub fn audit_native_escrow() -> Result<()> {
    let mut total = 0u64;
    for (asset, book) in Books::iter() {
        audit_book(&asset)?;
        total = total
            .checked_add(bid_collateral(&book, subnets::lot_size(&asset)?)?)
            .ok_or("aggregate bid collateral overflow")?;
    }
    if total != native_escrow() {
        return Err("market SILT escrow mismatch".into());
    }
    Ok(())
}

fn value(quantity: u64, price: u64, lot: u64) -> Result<u64> {
    if price == 0 || lot == 0 || quantity == 0 || quantity % lot != 0 {
        return Err("expected positive price and whole market lots".into());
    }
    (quantity / lot)
        .checked_mul(price)
        .ok_or_else(|| "SILT trade value overflow".into())
}

fn bid_collateral(book: &Book, lot: u64) -> Result<u64> {
    book.bids.iter().try_fold(0u64, |sum, order| {
        sum.checked_add(value(order.remaining, order.price, lot)?)
            .ok_or_else(|| "bid collateral overflow".into())
    })
}

fn save(asset: &AssetId, lot: u64, previous: u64, book: &Book) -> Result<()> {
    let current = bid_collateral(book, lot)?;
    if previous != current {
        let updated = native_escrow()
            .checked_sub(previous)
            .and_then(|other| other.checked_add(current))
            .ok_or("inconsistent market collateral")?;
        NativeEscrow::put(updated);
    }
    Books::insert(asset, book);
    Ok(())
}

fn atomic<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    with_transaction_opaque_err(|| match f() {
        Ok(result) => TransactionOutcome::Commit(Ok(result)),
        Err(error) => TransactionOutcome::Rollback(Err(error)),
    })
    .map_err(|_| "could not start market transaction")?
}

fn refund(asset: &AssetId, lot: u64, side: Side, order: &Order) -> Result<()> {
    match side {
        Side::Buy => add_balance(&order.owner, value(order.remaining, order.price, lot)?),
        Side::Sell => subnets::credit(asset, &order.owner, order.remaining),
    }
}

fn cancel(actor: &Account, asset: &AssetId, id: u64) -> Result<()> {
    let lot = subnets::lot_size(asset)?;
    let mut book = Books::get(asset);
    let previous = bid_collateral(&book, lot)?;
    let (side, rows, index) = if let Some(i) = book.bids.iter().position(|order| order.id == id) {
        (Side::Buy, &mut book.bids, i)
    } else if let Some(i) = book.asks.iter().position(|order| order.id == id) {
        (Side::Sell, &mut book.asks, i)
    } else {
        return Err("unknown order".into());
    };
    if rows[index].owner != *actor {
        return Err("only the order owner may cancel".into());
    }
    refund(asset, lot, side, &rows.remove(index))?;
    save(asset, lot, previous, &book)
}

fn place(actor: &Account, asset: &AssetId, side: Side, quantity: u64, price: u64) -> Result<()> {
    let lot = subnets::lot_size(asset)?;
    let collateral = value(quantity, price, lot)?;
    let mut book = Books::get(asset);
    let previous = bid_collateral(&book, lot)?;
    let (own, opposite, maker_side) = match side {
        Side::Buy => {
            debit_free(actor, collateral)?;
            (&mut book.bids, &mut book.asks, Side::Sell)
        }
        Side::Sell => {
            subnets::debit(asset, actor, quantity)?;
            (&mut book.asks, &mut book.bids, Side::Buy)
        }
    };
    let mut remaining = quantity;
    for maker in opposite.iter_mut() {
        let crosses = match side {
            Side::Buy => maker.price <= price,
            Side::Sell => maker.price >= price,
        };
        if remaining == 0 || !crosses {
            break;
        }
        if maker.owner == *actor {
            refund(asset, lot, maker_side, maker)?;
            maker.remaining = 0;
            continue;
        }
        let filled = remaining.min(maker.remaining);
        let (buyer, seller) = match side {
            Side::Buy => (actor, &maker.owner),
            Side::Sell => (&maker.owner, actor),
        };
        subnets::credit(asset, buyer, filled)?;
        let proceeds = value(filled, maker.price, lot)?;
        add_balance(seller, proceeds)?;
        if side == Side::Buy && maker.price < price {
            add_balance(actor, value(filled, price, lot)? - proceeds)?;
        }
        maker.remaining -= filled;
        remaining -= filled;
    }
    opposite.retain(|order| order.remaining != 0);
    if remaining > 0 {
        let index = own
            .iter()
            .position(|o| match side {
                Side::Buy => o.price < price,
                Side::Sell => o.price > price,
            })
            .unwrap_or(own.len());
        book.last_id = book.last_id.checked_add(1).ok_or("order id exhausted")?;
        own.try_insert(
            index,
            Order {
                id: book.last_id,
                owner: *actor,
                price,
                remaining,
            },
        )
        .map_err(|_| "order book side is full")?;
    }
    save(asset, lot, previous, &book)
}

// Sell only enough lots to cover a known SILT cost. Higher bids and earlier
// equal-price orders execute first. The last lot's change belongs to the payer.
fn sale_quote(
    actor: &Account,
    asset: &AssetId,
    lot: u64,
    bids: &Orders,
    floor: u64,
    cost: u64,
) -> Result<FeeQuote> {
    if cost == 0 || floor == 0 {
        return Err("zero cost or price floor".into());
    }
    let mut sold = 0u64;
    let mut proceeds = 0u64;
    let mut fills = Vec::new();
    for maker in bids {
        if maker.price < floor || proceeds >= cost {
            break;
        }
        if maker.owner == *actor {
            continue;
        }
        let lots = (maker.remaining / lot).min((cost - proceeds).div_ceil(maker.price));
        let quantity = lots * lot;
        sold = sold.checked_add(quantity).ok_or("fee quantity overflow")?;
        proceeds = proceeds
            .checked_add(value(quantity, maker.price, lot)?)
            .ok_or("fee proceeds overflow")?;
        fills.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
    }
    if proceeds < cost {
        return Err("insufficient funded bids".into());
    }
    Ok(FeeQuote {
        asset: asset.clone(),
        lot_size: lot,
        native_fee: cost,
        tokens_sold: sold,
        native_proceeds: proceeds,
        native_change: proceeds - cost,
        fills,
    })
}

pub fn quote_book_fee(
    actor: &Account,
    asset: &AssetId,
    min_price: u64,
    native_fee: u64,
) -> Result<FeeQuote> {
    let lot = subnets::lot_size(asset)?;
    sale_quote(
        actor,
        asset,
        lot,
        &Books::get(asset).bids,
        min_price,
        native_fee,
    )
}

// A plan is built from exactly this in-memory book in the same transaction.
fn fill_makers(
    rows: &mut Orders,
    fills: &[Fill],
    mut credit: impl FnMut(&Account, &Fill) -> Result<()>,
) -> Result<()> {
    let mut next = fills.iter().peekable();
    for maker in rows.iter_mut() {
        let Some(fill) = next.peek() else { break };
        if fill.maker_id == maker.id {
            maker.remaining = maker
                .remaining
                .checked_sub(fill.quantity)
                .ok_or("maker balance changed")?;
            credit(&maker.owner, fill)?;
            next.next();
        }
    }
    if next.next().is_some() {
        return Err("unmatched maker in settlement".into());
    }
    rows.retain(|maker| maker.remaining != 0);
    Ok(())
}

/// Removes exactly native_fee from market custody. The transaction executor
/// credits its fee pot once, even if the subsequent business call fails.
pub fn charge_book_fee(
    actor: &Account,
    height: u32,
    limits: &BookFee,
    native_fee: u64,
) -> Result<FeeQuote> {
    atomic(|| {
        if height > limits.valid_until {
            return Err("fee quote expired".into());
        }
        let asset = &limits.asset;
        let lot = subnets::lot_size(asset)?;
        let mut book = Books::get(asset);
        let previous = bid_collateral(&book, lot)?;
        let quote = sale_quote(actor, asset, lot, &book.bids, limits.min_price, native_fee)?;
        if quote.tokens_sold > limits.max_tokens
            || limits
                .max_change
                .is_some_and(|cap| quote.native_change > cap)
        {
            return Err("signed fee sale limit exceeded".into());
        }
        subnets::debit(asset, actor, quote.tokens_sold)?;
        fill_makers(&mut book.bids, &quote.fills, |owner, fill| {
            subnets::credit(asset, owner, fill.quantity)
        })?;
        if quote.native_change != 0 {
            add_balance(actor, quote.native_change)?;
        }
        save(asset, lot, previous, &book)?;
        Ok(quote)
    })
}

fn route(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    output: u64,
    source: &Book,
    target: &Book,
) -> Result<PathQuote> {
    if sell == buy || output == 0 {
        return Err("route needs distinct assets and positive output".into());
    }
    let input_lot = subnets::lot_size(sell)?;
    let output_lot = subnets::lot_size(buy)?;
    let wanted = output
        .div_ceil(output_lot)
        .checked_mul(output_lot)
        .ok_or("route output overflow")?;
    let mut remaining = wanted;
    let mut cost = 0u64;
    let mut asks = Vec::new();
    for maker in &target.asks {
        if remaining == 0 {
            break;
        }
        if maker.owner == *actor {
            continue;
        }
        let quantity = maker.remaining.min(remaining);
        cost = cost
            .checked_add(value(quantity, maker.price, output_lot)?)
            .ok_or("route cost overflow")?;
        remaining -= quantity;
        asks.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
    }
    if remaining != 0 {
        return Err("insufficient funded asks".into());
    }
    let sale = sale_quote(actor, sell, input_lot, &source.bids, 1, cost)?;
    Ok(PathQuote {
        sell: sell.clone(),
        buy: buy.clone(),
        input: sale.tokens_sold,
        output,
        native_change: sale.native_change,
        output_change: wanted - output,
        bids: sale.fills,
        asks,
    })
}

pub fn quote_path(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    output: u64,
) -> Result<PathQuote> {
    route(
        actor,
        sell,
        buy,
        output,
        &Books::get(sell),
        &Books::get(buy),
    )
}

fn path_pay(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    recipient: &Account,
    max_input: u64,
    min_output: u64,
) -> Result<()> {
    let mut source = Books::get(sell);
    let mut target = Books::get(buy);
    let plan = route(actor, sell, buy, min_output, &source, &target)?;
    if plan.input > max_input {
        return Err("signed route input limit exceeded".into());
    }
    let input_lot = subnets::lot_size(sell)?;
    let output_lot = subnets::lot_size(buy)?;
    let source_locked = bid_collateral(&source, input_lot)?;
    let target_locked = bid_collateral(&target, output_lot)?;
    subnets::debit(sell, actor, plan.input)?;
    fill_makers(&mut source.bids, &plan.bids, |owner, fill| {
        subnets::credit(sell, owner, fill.quantity)
    })?;
    fill_makers(&mut target.asks, &plan.asks, |owner, fill| {
        add_balance(owner, value(fill.quantity, fill.price, output_lot)?)
    })?;
    if plan.native_change > 0 {
        add_balance(actor, plan.native_change)?;
    }
    if plan.output_change > 0 {
        subnets::credit(buy, actor, plan.output_change)?;
    }
    subnets::credit(buy, recipient, plan.output)?;
    save(sell, input_lot, source_locked, &source)?;
    save(buy, output_lot, target_locked, &target)
}

pub fn dispatch(actor: &Account, height: u32, call: &MarketCall) -> Result<()> {
    atomic(|| match call {
        MarketCall::Place {
            asset,
            side,
            quantity,
            price,
        } => place(actor, asset, *side, *quantity, *price),
        MarketCall::Cancel { asset, id } => cancel(actor, asset, *id),
        MarketCall::PathPay {
            sell,
            buy,
            recipient,
            max_input,
            min_output,
            valid_until,
        } => {
            if height > *valid_until {
                return Err("path payment expired".into());
            }
            path_pay(actor, sell, buy, recipient, *max_input, *min_output)
        }
    })
}

#[cfg(test)]
mod tests;
