//! v22 rests new orders in price/time-ordered trie pages. v21 rows keep their
//! original IDs and price priority and leave the old book only as they are filled
//! or cancelled. All writes run inside the caller's market storage transaction.
use super::*;
use alloc::collections::BTreeMap;
use frame_support::pallet_prelude::Identity;

const PAGE_SIZE: u32 = 32;
type Page = BoundedVec<Order, ConstU32<PAGE_SIZE>>;
type Key = [u8; 16];
type Cursor = (u64, u64); // public price and order ID

#[derive(Clone, Default, Encode, Decode, TypeInfo)]
struct Summary {
    last_id: u64,
    bids: u64,
    asks: u64,
    ask_escrow: u64,
}

// Raw SCALE storage contract for independent custody readers. After the two
// Twox128 pallet/item prefixes (32 bytes), Blake2_128Concat includes 16 bytes
// of hash and the SCALE-encoded first key. Identity suffixes have no hash or
// length prefix: Key is 16 bytes and a big-endian order ID is 8 bytes.
#[frame_support::storage_alias(verbatim)]
type BookState = StorageMap<SiltMarket, Blake2_128Concat, AssetId, Summary>;
#[frame_support::storage_alias(verbatim)]
type OrderPages =
    StorageDoubleMap<SiltMarket, Blake2_128Concat, (AssetId, Side), Identity, Key, Page>;
#[frame_support::storage_alias(verbatim)]
type ById = StorageDoubleMap<SiltMarket, Blake2_128Concat, AssetId, Identity, [u8; 8], (Side, u64)>;
#[frame_support::storage_alias(verbatim)]
type ByOwner = StorageDoubleMap<
    SiltMarket,
    Blake2_128Concat,
    (AssetId, Account),
    Identity,
    [u8; 8],
    (Side, u64),
>;

fn summary(asset: &AssetId) -> Summary {
    BookState::get(asset).unwrap_or_else(|| {
        let old = Books::get(asset);
        Summary {
            last_id: old.last_id,
            bids: old.bids.len() as u64,
            asks: old.asks.len() as u64,
            // Old asks are backed by the subnet's fixed supply.
            ask_escrow: old.asks.iter().map(|order| order.remaining).sum(),
        }
    })
}

pub(super) fn counts(asset: &AssetId) -> (u64, u64, u64) {
    let state = summary(asset);
    (state.last_id, state.bids, state.asks)
}

pub(super) fn asks_locked(asset: &AssetId) -> u64 {
    summary(asset).ask_escrow
}

fn priority(side: Side, price: u64) -> u64 {
    match side {
        Side::Buy => !price,
        Side::Sell => price,
    }
}

fn key(side: Side, price: u64, id: u64) -> Key {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&priority(side, price).to_be_bytes());
    out[8..].copy_from_slice(&(id / u64::from(PAGE_SIZE)).to_be_bytes());
    out
}

/// Deliver best-price then original-ID priority across both layouts. Returning
/// false stops reading; a large book does not force a scan for a one-maker fill.
pub(super) fn visit(
    asset: &AssetId,
    side: Side,
    after: Option<Cursor>,
    mut consume: impl FnMut(&Order) -> Result<bool>,
) -> Result<()> {
    let prefix = (asset.clone(), side);
    let (first_page, next_pages) = match after {
        Some((price, id)) => {
            let start = key(side, price, id);
            let cursor = OrderPages::hashed_key_for(&prefix, start);
            (
                OrderPages::get(&prefix, start),
                OrderPages::iter_prefix_from(&prefix, cursor),
            )
        }
        None => (None, OrderPages::iter_prefix(&prefix)),
    };
    let cut = after.map(|(price, id)| (priority(side, price), id));
    let beyond = |order: &Order| cut.is_none_or(|c| (priority(side, order.price), order.id) > c);
    let mut modern = first_page
        .into_iter()
        .chain(next_pages.map(|(_, page)| page))
        .flatten()
        .skip_while(|row| !beyond(row))
        .peekable();
    let book = Books::get(asset);
    let rows = match side {
        Side::Buy => &book.bids,
        Side::Sell => &book.asks,
    };
    let mut legacy = rows[rows.partition_point(|row| !beyond(row))..]
        .iter()
        .peekable();
    loop {
        let from_old = match (legacy.peek(), modern.peek()) {
            (None, None) => break,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(a), Some(b)) => (priority(side, a.price), a.id) < (priority(side, b.price), b.id),
        };
        let keep_going = if from_old {
            consume(legacy.next().expect("compared legacy head"))?
        } else {
            consume(&modern.next().expect("compared paged head"))?
        };
        if !keep_going {
            break;
        }
    }
    Ok(())
}

pub(super) fn window(
    asset: &AssetId,
    side: Side,
    after: Option<Cursor>,
    limit: usize,
) -> Result<(Vec<Order>, bool)> {
    let mut out = Vec::new();
    let mut more = false;
    visit(asset, side, after, |row| {
        if out.len() == limit {
            more = true;
            return Ok(false);
        }
        out.push(row.clone());
        Ok(true)
    })?;
    Ok((out, more))
}

fn paged_order(asset: &AssetId, side: Side, price: u64, id: u64) -> Result<Order> {
    let page =
        OrderPages::get((asset.clone(), side), key(side, price, id)).ok_or("missing order page")?;
    page.binary_search_by_key(&id, |row| row.id)
        .map(|i| page[i].clone())
        .map_err(|_| "missing indexed order".into())
}

pub(super) fn find(asset: &AssetId, id: u64) -> Result<(Side, Order)> {
    if let Some((side, price)) = ById::get(asset, id.to_be_bytes()) {
        return Ok((side, paged_order(asset, side, price, id)?));
    }
    let book = Books::get(asset);
    for (side, rows) in [(Side::Buy, book.bids), (Side::Sell, book.asks)] {
        if let Some(row) = rows.into_iter().find(|row| row.id == id) {
            return Ok((side, row));
        }
    }
    Err("unknown order".into())
}

pub(super) fn owned(
    asset: &AssetId,
    owner: &Account,
    after: Option<u64>,
    limit: usize,
) -> Result<(Vec<(Side, Order)>, bool)> {
    let old = Books::get(asset);
    let mut out = Vec::new();
    if after.unwrap_or(0) < old.last_id {
        for (side, rows) in [(Side::Buy, old.bids), (Side::Sell, old.asks)] {
            out.extend(
                rows.into_iter()
                    .filter(|o| &o.owner == owner && o.id > after.unwrap_or(0))
                    .map(|o| (side, o)),
            );
        }
        out.sort_unstable_by_key(|(_, row)| row.id);
        if out.len() > limit {
            out.truncate(limit);
            return Ok((out, true));
        }
    }
    let prefix = (asset.clone(), *owner);
    let mut index = match after {
        Some(id) => {
            ByOwner::iter_prefix_from(&prefix, ByOwner::hashed_key_for(&prefix, id.to_be_bytes()))
        }
        None => ByOwner::iter_prefix(&prefix),
    };
    while let Some((id, (side, price))) = index.next() {
        if out.len() == limit {
            return Ok((out, true));
        }
        let row = paged_order(asset, side, price, u64::from_be_bytes(id))?;
        if &row.owner != owner {
            return Err("incorrect indexed owner".into());
        }
        out.push((side, row));
    }
    Ok((out, false))
}

pub(super) fn insert(asset: &AssetId, side: Side, order: &Order, lot: u64) -> Result<()> {
    let collateral = value(order.remaining, order.price, lot)?;
    let mut state = summary(asset);
    if state.last_id.checked_add(1) != Some(order.id) {
        return Err("invalid maker sequence".into());
    }
    state.last_id = order.id;
    match side {
        Side::Buy => {
            state.bids = state.bids.checked_add(1).ok_or("bid count overflow")?;
            NativeEscrow::put(
                native_escrow()
                    .checked_add(collateral)
                    .ok_or("aggregate bid collateral overflow")?,
            );
        }
        Side::Sell => {
            state.asks = state.asks.checked_add(1).ok_or("ask count overflow")?;
            state.ask_escrow = state
                .ask_escrow
                .checked_add(order.remaining)
                .ok_or("ask collateral overflow")?;
        }
    }
    let prefix = (asset.clone(), side);
    let page_key = key(side, order.price, order.id);
    let mut page = OrderPages::get(&prefix, page_key).unwrap_or_default();
    page.try_push(order.clone())
        .map_err(|_| "order page is full")?;
    OrderPages::insert(prefix, page_key, page);
    let id = order.id.to_be_bytes();
    ById::insert(asset, id, (side, order.price));
    ByOwner::insert((asset.clone(), order.owner), id, (side, order.price));
    BookState::insert(asset, state);
    Ok(())
}

// Every changed new page and the old bounded book are written at most once per batch.
pub(super) fn changes(
    asset: &AssetId,
    side: Side,
    changes: &[(Order, u64)],
    lot: u64,
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut state = summary(asset);
    let mut old = BTreeMap::new();
    let mut groups = BTreeMap::<Key, Vec<(&Order, u64)>>::new();
    let mut released = 0u64;
    let mut removed = 0u64;
    for (before, remaining) in changes {
        if *remaining >= before.remaining || *remaining % lot != 0 {
            return Err("invalid maker reduction".into());
        }
        let released_quantity = before.remaining - remaining;
        let delta = match side {
            Side::Buy => value(released_quantity, before.price, lot)?,
            Side::Sell => released_quantity,
        };
        released = released
            .checked_add(delta)
            .ok_or("order collateral overflow")?;
        if *remaining == 0 {
            removed += 1;
        }
        match ById::get(asset, before.id.to_be_bytes()) {
            Some((found_side, price)) if found_side == side && price == before.price => {
                groups
                    .entry(key(side, price, before.id))
                    .or_default()
                    .push((before, *remaining));
            }
            Some(_) => return Err("wrong indexed maker".into()),
            None => {
                if old.insert(before.id, (before, *remaining)).is_some() {
                    return Err("duplicate legacy maker".into());
                }
            }
        }
    }
    if !old.is_empty() {
        let mut book = Books::get(asset);
        let rows = match side {
            Side::Buy => &mut book.bids,
            Side::Sell => &mut book.asks,
        };
        for row in rows.iter_mut() {
            if let Some((before, remaining)) = old.remove(&row.id) {
                if row != before {
                    return Err("legacy maker changed".into());
                }
                row.remaining = remaining;
            }
        }
        if !old.is_empty() {
            return Err("unknown legacy maker".into());
        }
        rows.retain(|row| row.remaining != 0);
        Books::insert(asset, book);
    }
    let prefix = (asset.clone(), side);
    for (page_key, edits) in groups {
        let mut page = OrderPages::get(&prefix, page_key).ok_or("missing order page")?;
        for (before, remaining) in edits {
            let i = page
                .binary_search_by_key(&before.id, |row| row.id)
                .map_err(|_| "missing indexed maker")?;
            if &page[i] != before {
                return Err("indexed maker changed".into());
            }
            page[i].remaining = remaining;
            if remaining == 0 {
                let id = before.id.to_be_bytes();
                ById::remove(asset, id);
                ByOwner::remove((asset.clone(), before.owner), id);
            }
        }
        page.retain(|row| row.remaining != 0);
        if page.is_empty() {
            OrderPages::remove(&prefix, page_key);
        } else {
            OrderPages::insert(&prefix, page_key, page);
        }
    }
    match side {
        Side::Buy => {
            state.bids = state
                .bids
                .checked_sub(removed)
                .ok_or("inconsistent bid count")?;
            NativeEscrow::put(
                native_escrow()
                    .checked_sub(released)
                    .ok_or("inconsistent SILT escrow")?,
            );
        }
        Side::Sell => {
            state.asks = state
                .asks
                .checked_sub(removed)
                .ok_or("inconsistent ask count")?;
            state.ask_escrow = state
                .ask_escrow
                .checked_sub(released)
                .ok_or("inconsistent alpha escrow")?;
        }
    }
    BookState::insert(asset, state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(id: u64, owner: u8, price: u64) -> Order {
        Order {
            id,
            owner: [owner; 32],
            price,
            remaining: 10,
        }
    }

    #[test]
    fn legacy_and_trie_orders_merge_with_exclusive_cursors_and_asset_owner_isolation() {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
            let unrelated: AssetId = b"SCI".to_vec().try_into().unwrap();
            Books::insert(
                &asset,
                Book {
                    last_id: 31,
                    bids: vec![order(2, 1, 12), order(1, 2, 10)].try_into().unwrap(),
                    asks: vec![order(6, 1, 20)].try_into().unwrap(),
                },
            );
            NativeEscrow::put(220u64);
            for row in [
                order(32, 1, 10),
                order(33, 2, 13),
                order(34, 1, 12),
                order(35, 1, 10),
            ] {
                insert(&asset, Side::Buy, &row, 1).unwrap();
            }
            insert(&asset, Side::Sell, &order(36, 1, 20), 1).unwrap();
            insert(&unrelated, Side::Buy, &order(1, 1, 1), 1).unwrap();
            assert_eq!(counts(&asset), (36, 6, 2));
            assert_eq!(asks_locked(&asset), 20);
            let mut cursor = None;
            let mut ordered = Vec::new();
            loop {
                let (rows, more) = window(&asset, Side::Buy, cursor, 2).unwrap();
                ordered.extend(rows.iter().map(|o| o.id));
                cursor = rows.last().map(|o| (o.price, o.id));
                if !more {
                    break;
                }
            }
            assert_eq!(ordered, [33, 2, 34, 1, 32, 35]);
            let (owner, more) = owned(&asset, &[1; 32], Some(2), 3).unwrap();
            assert!(more);
            assert_eq!(
                owner.iter().map(|(_, o)| o.id).collect::<Vec<_>>(),
                [6, 32, 34]
            );
            assert_eq!(
                owned(&asset, &[1; 32], Some(34), 2)
                    .unwrap()
                    .0
                    .iter()
                    .map(|(_, o)| o.id)
                    .collect::<Vec<_>>(),
                [35, 36]
            );
            assert_eq!(find(&asset, 2).unwrap(), (Side::Buy, order(2, 1, 12)));
            assert_eq!(find(&unrelated, 1).unwrap(), (Side::Buy, order(1, 1, 1)));
        });
    }

    #[test]
    fn mixed_batch_updates_remove_only_closed_rows_indexes_and_escrow() {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset: AssetId = b"TEST".to_vec().try_into().unwrap();
            let a = order(7, 1, 10);
            let b = order(8, 1, 10);
            let c = order(9, 2, 10);
            Books::insert(
                &asset,
                Book {
                    last_id: 7,
                    bids: vec![a.clone()].try_into().unwrap(),
                    asks: Default::default(),
                },
            );
            NativeEscrow::put(50u64);
            insert(&asset, Side::Buy, &b, 2).unwrap();
            insert(&asset, Side::Buy, &c, 2).unwrap();
            changes(
                &asset,
                Side::Buy,
                &[(a.clone(), 0), (b.clone(), 2), (c.clone(), 0)],
                2,
            )
            .unwrap();
            assert_eq!(counts(&asset), (9, 1, 0));
            assert_eq!(native_escrow(), 10);
            assert!(find(&asset, a.id).is_err() && find(&asset, c.id).is_err());
            let partial = find(&asset, b.id).unwrap().1;
            assert_eq!(partial.remaining, 2);
            assert_eq!(
                owned(&asset, &b.owner, None, 4).unwrap(),
                (vec![(Side::Buy, partial.clone())], false)
            );
            changes(&asset, Side::Buy, &[(partial, 0)], 2).unwrap();
            assert_eq!(
                OrderPages::iter_prefix((asset.clone(), Side::Buy)).count(),
                0
            );
            assert_eq!(ById::iter_prefix(&asset).count(), 0);
            assert_eq!(ByOwner::iter_prefix((asset.clone(), b.owner)).count(), 0);
            assert_eq!(counts(&asset), (9, 0, 0));
            assert_eq!(native_escrow(), 0);
        });
    }
}

#[cfg(test)]
mod differential;
