//! Each subnet's alpha trades against SILT on a funded order book.
//! Prices are SILT grains per lot of that alpha.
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
/// Maximum complete book supported by the legacy one-shot query and v21 storage encoding.
pub const MAX_RESTING_ORDERS: u32 = 1_024;
pub const MAX_INSPECTED_PER_LEG: usize = 1_024;
const SCAN_LIMIT: &str = "market operation exceeds the 1024-order inspection limit per leg";
pub const MAX_MAKERS_PER_LEG: usize = 256;
const MATCH_LIMIT: &str = "market operation exceeds the 256-maker limit per leg";
type Orders = BoundedVec<Order, ConstU32<MAX_RESTING_ORDERS>>;
mod offers;
mod pages;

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
    /// Cross strictly better bids. An equal-price bid and passive ask may coexist.
    PassiveSell {
        asset: AssetId,
        quantity: u64,
        price: u64,
    },
    /// Owner-authorized atomic cancellation and replacement with fresh time priority.
    Replace {
        asset: AssetId,
        id: u64,
        side: Side,
        quantity: u64,
        price: u64,
    },
    /// Immediate-or-cancel, with a worst price and a minimum acceptable fill in asset grains.
    Immediate {
        asset: AssetId,
        side: Side,
        quantity: u64,
        price: u64,
        min_fill: u64,
    },
    PathSend {
        sell: AssetId,
        buy: AssetId,
        recipient: Account,
        input: u64,
        min_output: u64,
        valid_until: u32,
    },
    /// The opposite orientation of a passive offer on this SILT pair.
    PassiveBuy {
        asset: AssetId,
        quantity: u64,
        price: u64,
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

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct BookPage {
    pub last_id: u64,
    pub total: u64,
    pub orders: Vec<Order>,
    pub next: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct OwnOrdersPage {
    pub orders: Vec<(Side, Order)>,
    pub next: Option<u64>,
}

pub fn page(
    asset: &AssetId,
    side: Side,
    after: Option<(u64, u64)>,
    limit: u16,
) -> Result<BookPage> {
    subnets::lot_size(asset)?;
    if !(1..=64).contains(&limit) {
        return Err("order page size must be between 1 and 64".into());
    }
    let (last_id, bids, asks) = pages::counts(asset);
    let (orders, more) = pages::window(asset, side, after, usize::from(limit))?;
    let next = orders.last().filter(|_| more).map(|o| (o.price, o.id));
    Ok(BookPage {
        last_id,
        total: if side == Side::Buy { bids } else { asks },
        orders,
        next,
    })
}

pub fn owned(
    asset: &AssetId,
    account: &Account,
    after: Option<u64>,
    limit: u16,
) -> Result<OwnOrdersPage> {
    subnets::lot_size(asset)?;
    if !(1..=64).contains(&limit) {
        return Err("order page size must be between 1 and 64".into());
    }
    let (orders, more) = pages::owned(asset, account, after, usize::from(limit))?;
    let next = orders.last().filter(|_| more).map(|(_, o)| o.id);
    Ok(OwnOrdersPage { orders, next })
}

pub fn book(asset: &AssetId) -> Result<Book> {
    subnets::lot_size(asset)?;
    let (last_id, bids, asks) = pages::counts(asset);
    if bids.max(asks) > u64::from(MAX_RESTING_ORDERS) {
        return Err("complete book exceeds legacy query size; use BookPage".into());
    }
    prefix_book(asset, last_id, bids, asks)
}

#[derive(Serialize)]
pub struct BookDepth {
    pub total_bids: u64,
    pub total_asks: u64,
}

pub fn snapshot_book(asset: &AssetId) -> Result<(Book, Option<BookDepth>)> {
    let (last, bids, asks) = pages::counts(asset);
    let partial = (bids.max(asks) > u64::from(MAX_RESTING_ORDERS)).then_some(BookDepth {
        total_bids: bids,
        total_asks: asks,
    });
    Ok((prefix_book(asset, last, bids, asks)?, partial))
}

fn prefix_book(asset: &AssetId, last_id: u64, bids: u64, asks: u64) -> Result<Book> {
    let side = |side, n: u64| -> Result<Orders> {
        let limit = n.min(u64::from(MAX_RESTING_ORDERS)) as usize;
        let (rows, more) = pages::window(asset, side, None, limit)?;
        if more != (n > limit as u64) || rows.len() != limit {
            return Err("inconsistent order count".into());
        }
        rows.try_into()
            .map_err(|_| "legacy book size exceeded".into())
    };
    Ok(Book {
        last_id,
        bids: side(Side::Buy, bids)?,
        asks: side(Side::Sell, asks)?,
    })
}

pub fn native_escrow() -> u64 {
    NativeEscrow::get()
}

pub fn token_escrow(asset: &AssetId) -> u64 {
    pages::asks_locked(asset)
}

/// Independent full-history replay check. Block dispatch uses bounded scans.
fn audit_pair(asset: &AssetId) -> Result<u64> {
    let lot = subnets::lot_size(asset)?;
    let (last, bids, asks) = pages::counts(asset);
    let mut ids = alloc::collections::BTreeSet::new();
    let mut native = 0u64;
    let mut alpha = 0u64;
    let mut top = [None; 2];
    for (index, side, expected) in [(0, Side::Buy, bids), (1, Side::Sell, asks)] {
        let mut previous: Option<(u64, u64)> = None;
        let mut count = 0u64;
        pages::visit(asset, side, None, |o| {
            let funds = value(o.remaining, o.price, lot)?;
            if o.id == 0 || o.id > last || !ids.insert(o.id) {
                return Err("invalid maker sequence".into());
            }
            if let Some((price, id)) = previous {
                let better = if side == Side::Buy {
                    price > o.price
                } else {
                    price < o.price
                };
                if !(better || (price == o.price && id < o.id)) {
                    return Err("makers violate price/time priority".into());
                }
            } else {
                top[index] = Some(o.price);
            }
            if side == Side::Buy {
                native = native.checked_add(funds).ok_or("bid escrow overflow")?;
            } else {
                alpha = alpha
                    .checked_add(o.remaining)
                    .ok_or("ask escrow overflow")?;
            }
            previous = Some((o.price, o.id));
            count = count.checked_add(1).ok_or("order count overflow")?;
            Ok(true)
        })?;
        if count != expected {
            return Err("order count mismatch".into());
        }
    }
    if matches!(top, [Some(bid),Some(ask)] if bid > ask) {
        return Err("unmatched crossed prices".into());
    }
    if alpha != token_escrow(asset) {
        return Err("market alpha escrow mismatch".into());
    }
    Ok(native)
}

pub fn audit_book(asset: &AssetId) -> Result<()> {
    audit_pair(asset).map(|_| ())
}

pub fn audit_native_escrow() -> Result<()> {
    let mut total = 0u64;
    for (asset, _) in subnets::entries() {
        total = total
            .checked_add(audit_pair(&asset)?)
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

/// Returns true only when an unvisited order remains beyond the inspection budget.
fn scan_leg(
    asset: &AssetId,
    side: Side,
    mut f: impl FnMut(&Order) -> Result<bool>,
) -> Result<bool> {
    let mut inspected = 0;
    let mut exhausted = false;
    pages::visit(asset, side, None, |maker| {
        if inspected == MAX_INSPECTED_PER_LEG {
            exhausted = true;
            return Ok(false);
        }
        inspected += 1;
        f(maker)
    })?;
    Ok(exhausted)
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
    let (side, order) = pages::find(asset, id)?;
    if order.owner != *actor {
        return Err("only the order owner may cancel".into());
    }
    refund(asset, lot, side, &order)?;
    pages::changes(asset, side, &[(order, 0)], lot)
}

fn place(actor: &Account, asset: &AssetId, side: Side, quantity: u64, price: u64) -> Result<()> {
    place_order(actor, asset, side, quantity, price, OfferMode::Limit)
}

enum OfferMode {
    Limit,
    Passive,
    Immediate(u64),
}

fn place_order(
    actor: &Account,
    asset: &AssetId,
    side: Side,
    quantity: u64,
    price: u64,
    mode: OfferMode,
) -> Result<()> {
    let lot = subnets::lot_size(asset)?;
    let collateral = value(quantity, price, lot)?;
    let maker_side = match side {
        Side::Buy => {
            debit_free(actor, collateral)?;
            Side::Sell
        }
        Side::Sell => {
            subnets::debit(asset, actor, quantity)?;
            Side::Buy
        }
    };
    let mut remaining = quantity;
    let mut changes = Vec::new();
    let exhausted = scan_leg(asset, maker_side, |maker| {
        let crosses = match side {
            Side::Buy if matches!(mode, OfferMode::Passive) => maker.price < price,
            Side::Buy => maker.price <= price,
            Side::Sell if matches!(mode, OfferMode::Passive) => maker.price > price,
            Side::Sell => maker.price >= price,
        };
        if !crosses {
            return Ok(false);
        }
        if maker.owner == *actor && matches!(mode, OfferMode::Immediate(_)) {
            return Ok(true);
        }
        if changes.len() == MAX_MAKERS_PER_LEG {
            if matches!(mode, OfferMode::Immediate(_)) {
                return Ok(false);
            }
            return Err(MATCH_LIMIT.into());
        }
        if maker.owner == *actor {
            refund(asset, lot, maker_side, maker)?;
            changes.push((maker.clone(), 0));
            return Ok(true);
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
        changes.push((maker.clone(), maker.remaining - filled));
        remaining -= filled;
        Ok(remaining != 0)
    })?;
    if exhausted && remaining > 0 && !matches!(mode, OfferMode::Immediate(_)) {
        return Err(SCAN_LIMIT.into());
    }
    pages::changes(asset, maker_side, &changes, lot)?;
    if let OfferMode::Immediate(minimum) = mode {
        if minimum % lot != 0 || quantity - remaining < minimum {
            return Err("immediate order minimum fill unavailable".into());
        }
        if remaining > 0 {
            match side {
                Side::Buy => add_balance(actor, value(remaining, price, lot)?)?,
                Side::Sell => subnets::credit(asset, actor, remaining)?,
            }
        }
    } else if remaining > 0 {
        let id = pages::counts(asset)
            .0
            .checked_add(1)
            .ok_or("order id exhausted")?;
        pages::insert(
            asset,
            side,
            &Order {
                id,
                owner: *actor,
                price,
                remaining,
            },
            lot,
        )?;
    }
    Ok(())
}

// Fill plans retain the makers from the same sorted snapshot until settlement.
// Quote replies expose only the allocation and monetary limits.
fn sale_quote(
    actor: &Account,
    asset: &AssetId,
    lot: u64,
    floor: u64,
    cost: u64,
) -> Result<(FeeQuote, Vec<Order>)> {
    if cost == 0 || floor == 0 {
        return Err("zero cost or price floor".into());
    }
    let mut sold = 0u64;
    let mut proceeds = 0u64;
    let mut makers = Vec::new();
    let mut fills = Vec::new();
    let exhausted = scan_leg(asset, Side::Buy, |maker| {
        if maker.price < floor {
            return Ok(false);
        }
        if maker.owner == *actor {
            return Ok(true);
        }
        if fills.len() == MAX_MAKERS_PER_LEG {
            return Err(MATCH_LIMIT.into());
        }
        let lots = (maker.remaining / lot).min((cost - proceeds).div_ceil(maker.price));
        let quantity = lots * lot;
        sold = sold.checked_add(quantity).ok_or("fee quantity overflow")?;
        proceeds = proceeds
            .checked_add(value(quantity, maker.price, lot)?)
            .ok_or("fee proceeds overflow")?;
        makers.push(maker.clone());
        fills.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
        Ok(proceeds < cost)
    })?;
    if proceeds < cost {
        return Err(if exhausted {
            SCAN_LIMIT
        } else {
            "insufficient funded bids"
        }
        .into());
    }
    Ok((
        FeeQuote {
            asset: asset.clone(),
            lot_size: lot,
            native_fee: cost,
            tokens_sold: sold,
            native_proceeds: proceeds,
            native_change: proceeds - cost,
            fills,
        },
        makers,
    ))
}

pub fn quote_book_fee(
    actor: &Account,
    asset: &AssetId,
    min_price: u64,
    native_fee: u64,
) -> Result<FeeQuote> {
    sale_quote(
        actor,
        asset,
        subnets::lot_size(asset)?,
        min_price,
        native_fee,
    )
    .map(|(quote, _)| quote)
}

fn fill_makers(
    asset: &AssetId,
    side: Side,
    lot: u64,
    makers: Vec<Order>,
    fills: &[Fill],
    mut credit: impl FnMut(&Account, &Fill) -> Result<()>,
) -> Result<()> {
    if makers.len() != fills.len() {
        return Err("maker snapshot differs".into());
    }
    let mut changes = Vec::with_capacity(makers.len());
    for (maker, fill) in makers.into_iter().zip(fills) {
        if maker.id != fill.maker_id || maker.price != fill.price {
            return Err("maker quote changed".into());
        }
        let remaining = maker
            .remaining
            .checked_sub(fill.quantity)
            .ok_or("maker balance changed")?;
        credit(&maker.owner, fill)?;
        changes.push((maker, remaining));
    }
    pages::changes(asset, side, &changes, lot)
}

/// Removes exactly native_fee from market custody. The executor credits its fee pot once.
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
        let (quote, makers) = sale_quote(actor, asset, lot, limits.min_price, native_fee)?;
        if quote.tokens_sold > limits.max_tokens
            || limits.max_change.is_some_and(|v| quote.native_change > v)
        {
            return Err("signed fee sale limit exceeded".into());
        }
        subnets::debit(asset, actor, quote.tokens_sold)?;
        fill_makers(
            asset,
            Side::Buy,
            lot,
            makers,
            &quote.fills,
            |owner, fill| subnets::credit(asset, owner, fill.quantity),
        )?;
        if quote.native_change != 0 {
            add_balance(actor, quote.native_change)?;
        }
        Ok(quote)
    })
}

struct Route {
    quote: PathQuote,
    bid_makers: Vec<Order>,
    ask_makers: Vec<Order>,
}

fn route(actor: &Account, sell: &AssetId, buy: &AssetId, output: u64) -> Result<Route> {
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
    let mut ask_makers = Vec::new();
    let exhausted = scan_leg(buy, Side::Sell, |maker| {
        if maker.owner == *actor {
            return Ok(true);
        }
        if asks.len() == MAX_MAKERS_PER_LEG {
            return Err(MATCH_LIMIT.into());
        }
        let quantity = maker.remaining.min(remaining);
        cost = cost
            .checked_add(value(quantity, maker.price, output_lot)?)
            .ok_or("route cost overflow")?;
        remaining -= quantity;
        ask_makers.push(maker.clone());
        asks.push(Fill {
            maker_id: maker.id,
            price: maker.price,
            quantity,
        });
        Ok(remaining != 0)
    })?;
    if remaining != 0 {
        return Err(if exhausted {
            SCAN_LIMIT
        } else {
            "insufficient funded asks"
        }
        .into());
    }
    let (sale, bid_makers) = sale_quote(actor, sell, input_lot, 1, cost)?;
    Ok(Route {
        quote: PathQuote {
            sell: sell.clone(),
            buy: buy.clone(),
            input: sale.tokens_sold,
            output,
            native_change: sale.native_change,
            output_change: wanted - output,
            bids: sale.fills,
            asks,
        },
        bid_makers,
        ask_makers,
    })
}

pub fn quote_path(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    output: u64,
) -> Result<PathQuote> {
    route(actor, sell, buy, output).map(|plan| plan.quote)
}

pub use offers::quote_send;

fn path_pay(
    actor: &Account,
    sell: &AssetId,
    buy: &AssetId,
    recipient: &Account,
    max_input: u64,
    min_output: u64,
) -> Result<()> {
    let plan = route(actor, sell, buy, min_output)?;
    if plan.quote.input > max_input {
        return Err("signed route input limit exceeded".into());
    }
    settle_route(actor, recipient, plan)
}

fn settle_route(actor: &Account, recipient: &Account, plan: Route) -> Result<()> {
    let Route {
        quote,
        bid_makers,
        ask_makers,
    } = plan;
    let sell = &quote.sell;
    let buy = &quote.buy;
    let input_lot = subnets::lot_size(sell)?;
    let output_lot = subnets::lot_size(buy)?;
    subnets::debit(sell, actor, quote.input)?;
    fill_makers(
        sell,
        Side::Buy,
        input_lot,
        bid_makers,
        &quote.bids,
        |owner, fill| subnets::credit(sell, owner, fill.quantity),
    )?;
    fill_makers(
        buy,
        Side::Sell,
        output_lot,
        ask_makers,
        &quote.asks,
        |owner, fill| add_balance(owner, value(fill.quantity, fill.price, output_lot)?),
    )?;
    if quote.native_change > 0 {
        add_balance(actor, quote.native_change)?;
    }
    if quote.output_change > 0 {
        subnets::credit(buy, actor, quote.output_change)?;
    }
    subnets::credit(buy, recipient, quote.output)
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
        MarketCall::PassiveSell {
            asset,
            quantity,
            price,
        } => place_order(
            actor,
            asset,
            Side::Sell,
            *quantity,
            *price,
            OfferMode::Passive,
        ),
        MarketCall::PassiveBuy {
            asset,
            quantity,
            price,
        } => place_order(
            actor,
            asset,
            Side::Buy,
            *quantity,
            *price,
            OfferMode::Passive,
        ),
        MarketCall::Immediate {
            asset,
            side,
            quantity,
            price,
            min_fill,
        } => place_order(
            actor,
            asset,
            *side,
            *quantity,
            *price,
            OfferMode::Immediate(*min_fill),
        ),
        MarketCall::Replace {
            asset,
            id,
            side,
            quantity,
            price,
        } => {
            cancel(actor, asset, *id)?;
            place(actor, asset, *side, *quantity, *price)
        }
        MarketCall::PathSend {
            sell,
            buy,
            recipient,
            input,
            min_output,
            valid_until,
        } => {
            if height > *valid_until {
                return Err("path payment expired".into());
            }
            offers::path_send(actor, sell, buy, recipient, *input, *min_output)
        }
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

/// Immediately take funded asks in price/time order. The caller pays only for executed
/// whole lots, at the maker price. Own offers remain on the book. No bid is posted.
fn take_asks(
    actor: &Account,
    asset: &AssetId,
    exact_quantity: Option<u64>,
    max_price: u64,
    max_spend: u64,
) -> Result<(u64, u64)> {
    atomic(|| {
        let lot = subnets::lot_size(asset)?;
        if max_price == 0 || max_spend == 0 {
            return Err("purchase price and spend limits must be positive".into());
        }
        if exact_quantity.is_some_and(|n| n == 0 || n % lot != 0) {
            return Err("purchase quantity must be positive whole market lots".into());
        }
        let mut spent = 0u64;
        let mut bought = 0u64;
        let mut fills = Vec::new();
        let mut makers = Vec::new();
        let exhausted = scan_leg(asset, Side::Sell, |maker| {
            if maker.price > max_price || max_spend - spent < maker.price {
                return Ok(false);
            }
            if maker.owner == *actor {
                return Ok(true);
            }
            if fills.len() == MAX_MAKERS_PER_LEG {
                if exact_quantity.is_some() {
                    return Err(MATCH_LIMIT.into());
                }
                return Ok(false);
            }
            let lots = (maker.remaining / lot)
                .min((max_spend - spent) / maker.price)
                .min(exact_quantity.map_or(u64::MAX, |wanted| (wanted - bought) / lot));
            // Each product is bounded by the maker's remaining quantity or the unspent budget.
            let quantity = lots * lot;
            spent += lots * maker.price;
            bought = bought
                .checked_add(quantity)
                .ok_or("purchased quantity overflow")?;
            makers.push(maker.clone());
            fills.push(Fill {
                maker_id: maker.id,
                price: maker.price,
                quantity,
            });
            Ok(exact_quantity != Some(bought) && max_spend - spent >= maker.price)
        })?;
        if exact_quantity.is_some_and(|wanted| bought != wanted) {
            return Err(if exhausted {
                SCAN_LIMIT
            } else {
                "insufficient funded asks within purchase limits"
            }
            .into());
        }
        if bought != 0 {
            debit_free(actor, spent)?;
            fill_makers(asset, Side::Sell, lot, makers, &fills, |seller, fill| {
                add_balance(seller, value(fill.quantity, fill.price, lot)?)
            })?;
            subnets::credit(asset, actor, bought)?;
        }
        Ok((spent, bought))
    })
}

pub fn buy_exact(
    actor: &Account,
    asset: &AssetId,
    quantity: u64,
    max_price: u64,
    max_spend: u64,
) -> Result<u64> {
    take_asks(actor, asset, Some(quantity), max_price, max_spend).map(|(spent, _)| spent)
}

pub(crate) fn buy_with_budget(
    actor: &Account,
    asset: &AssetId,
    max_price: u64,
    max_spend: u64,
) -> Result<(u64, u64)> {
    take_asks(actor, asset, None, max_price, max_spend)
}

#[cfg(test)]
mod tests;
