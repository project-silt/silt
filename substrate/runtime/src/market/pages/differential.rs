//! Compare actual funded orders, executed partial fills and failed cancellation
//! retries against a plain list sorted independently after every set of actions.
use super::*;
use crate::market::tests::earned_asset;
use crate::{Free, Runtime};

fn owner(i: usize) -> Account {
    [i as u8; 32]
}

struct Reference {
    orders: Vec<(Side, Order)>,
    native: [u64; 4],
    alpha: [u64; 4],
    last_id: u64,
}

impl Reference {
    fn rest(&mut self, side: Side, who: usize, price: u64, quantity: u64) {
        self.last_id += 1;
        match side {
            Side::Buy => self.native[who] -= price * quantity,
            Side::Sell => self.alpha[who] -= quantity,
        }
        self.orders.push((
            side,
            Order {
                id: self.last_id,
                owner: owner(who),
                price,
                remaining: quantity,
            },
        ));
    }

    fn sorted(&self, side: Side) -> Vec<Order> {
        let mut rows: Vec<_> = self
            .orders
            .iter()
            .filter(|(s, _)| *s == side)
            .map(|(_, o)| o.clone())
            .collect();
        rows.sort_by(|a, b| {
            let price = match side {
                Side::Buy => b.price.cmp(&a.price),
                Side::Sell => a.price.cmp(&b.price),
            };
            price.then_with(|| a.id.cmp(&b.id))
        });
        rows
    }

    fn check(&self, asset: &AssetId, retired: Option<(Side, Order)>) {
        let bids = self.sorted(Side::Buy);
        let asks = self.sorted(Side::Sell);
        assert_eq!(
            counts(asset),
            (self.last_id, bids.len() as u64, asks.len() as u64)
        );
        assert_eq!(
            native_escrow(),
            bids.iter().map(|o| o.remaining * o.price).sum::<u64>()
        );
        assert_eq!(
            asks_locked(asset),
            asks.iter().map(|o| o.remaining).sum::<u64>()
        );
        for (side, expected) in [(Side::Buy, bids), (Side::Sell, asks)] {
            let mut cursor = None;
            let mut found = Vec::new();
            loop {
                let (batch, more) = window(asset, side, cursor, 3).unwrap();
                cursor = batch.last().map(|o| (o.price, o.id));
                found.extend(batch);
                if !more {
                    break;
                }
            }
            assert_eq!(found, expected);
            if let Some((s, old)) = &retired {
                if *s == side {
                    let next: Vec<_> = expected
                        .into_iter()
                        .filter(|o| {
                            if o.price == old.price {
                                o.id > old.id
                            } else if side == Side::Buy {
                                o.price < old.price
                            } else {
                                o.price > old.price
                            }
                        })
                        .take(4)
                        .collect();
                    assert_eq!(
                        window(asset, side, Some((old.price, old.id)), 4).unwrap().0,
                        next
                    );
                }
            }
        }
        for i in 0..4 {
            assert_eq!(Free::<Runtime>::get(owner(i)), self.native[i]);
            assert_eq!(subnets::balance(asset, &owner(i)), self.alpha[i]);
            let expected: Vec<_> = self
                .orders
                .iter()
                .filter(|(_, o)| o.owner == owner(i))
                .cloned()
                .collect();
            let mut rows = Vec::new();
            let mut cursor = None;
            loop {
                let (batch, more) = owned(asset, &owner(i), cursor, 4).unwrap();
                cursor = batch.last().map(|(_, o)| o.id);
                rows.extend(batch);
                if !more {
                    break;
                }
            }
            assert_eq!(rows, expected);
        }
    }
}

#[test]
fn funded_place_partial_fill_cancel_and_retry_follow_an_independent_price_time_book() {
    sp_io::TestExternalities::default().execute_with(|| {
        let asset = earned_asset(b"DIFF", 1, owner(3));
        for i in 0..4 {
            add_balance(&owner(i), 100_000).unwrap();
            if i != 3 {
                subnets::debit(&asset, &owner(3), 1000).unwrap();
                subnets::credit(&asset, &owner(i), 1000).unwrap();
            }
        }
        let mut model = Reference {
            orders: Vec::new(),
            last_id: 0,
            native: [100_000; 4],
            alpha: core::array::from_fn(|i| subnets::balance(&asset, &owner(i))),
        };
        // Store four fully funded orders in the exact v21 representation.
        for (side, who, price) in [
            (Side::Buy, 0, 12),
            (Side::Sell, 1, 20),
            (Side::Buy, 2, 11),
            (Side::Sell, 0, 21),
        ] {
            model.rest(side, who, price, 10);
            match side {
                Side::Buy => debit_free(&owner(who), price * 10).unwrap(),
                Side::Sell => subnets::debit(&asset, &owner(who), 10).unwrap(),
            }
        }
        Books::insert(
            &asset,
            Book {
                last_id: model.last_id,
                bids: model.sorted(Side::Buy).try_into().unwrap(),
                asks: model.sorted(Side::Sell).try_into().unwrap(),
            },
        );
        NativeEscrow::put(230u64);
        model.check(&asset, None);
        let mut rng = 412u32;
        for step in 0..112 {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            let who = ((rng >> 8) % 3) as usize;
            let side = if rng & 4 == 0 { Side::Buy } else { Side::Sell };
            let price = if side == Side::Buy { 10 } else { 20 } + u64::from((rng >> 24) % 4);
            let calls = |who: usize, call| super::super::dispatch(&owner(who), 10, &call);
            calls(
                who,
                MarketCall::Place {
                    asset: asset.clone(),
                    side,
                    price,
                    quantity: 10,
                },
            )
            .unwrap();
            model.rest(side, who, price, 10);
            if step % 5 == 0 {
                let maker = model.sorted(side)[0].clone();
                let qty = maker.remaining.min(2);
                let model_row = model
                    .orders
                    .iter_mut()
                    .find(|(_, o)| o.id == maker.id)
                    .unwrap();
                model_row.1.remaining -= qty;
                let who = usize::from(maker.owner[0]);
                let taker_side = match side {
                    Side::Buy => {
                        model.native[3] += qty * maker.price;
                        model.alpha[3] -= qty;
                        model.alpha[who] += qty;
                        Side::Sell
                    }
                    Side::Sell => {
                        model.native[3] -= qty * maker.price;
                        model.alpha[3] += qty;
                        model.native[who] += qty * maker.price;
                        Side::Buy
                    }
                };
                calls(
                    3,
                    MarketCall::Immediate {
                        asset: asset.clone(),
                        side: taker_side,
                        quantity: qty,
                        price: maker.price,
                        min_fill: qty,
                    },
                )
                .unwrap();
                model.orders.retain(|(_, o)| o.remaining != 0);
            }
            if step % 7 == 0 {
                let (s, row) = model.orders.remove((rng as usize) % model.orders.len());
                let who = usize::from(row.owner[0]);
                let cancel = MarketCall::Cancel {
                    asset: asset.clone(),
                    id: row.id,
                };
                calls(who, cancel.clone()).unwrap();
                match s {
                    Side::Buy => model.native[who] += row.remaining * row.price,
                    Side::Sell => model.alpha[who] += row.remaining,
                }
                assert!(calls(who, cancel).is_err());
                assert!(find(&asset, row.id).is_err());
                model.check(&asset, Some((s, row)));
            } else if step % 10 == 0 {
                model.check(&asset, None)
            }
        }
        model.check(&asset, None);
        subnets::audit(&asset, asks_locked(&asset)).unwrap();
    });
}

#[test]
fn trie_proof_reads_scale_with_examined_price_pages() {
    for shape in ["one price", "distinct prices"] {
        let asset: AssetId = b"DEPTH".to_vec().try_into().unwrap();
        let mut ext = sp_io::TestExternalities::default();
        ext.execute_with(|| {
            for id in 1u64..=2048 {
                let mut maker = [0; 32];
                maker[..8].copy_from_slice(&id.to_le_bytes());
                let price = if shape == "one price" { 7 } else { id };
                let row = Order {
                    owner: maker,
                    id,
                    price,
                    remaining: 1,
                };
                insert(&asset, Side::Buy, &row, 1).unwrap();
            }
        });
        ext.commit_all().unwrap();
        let mut previous = 0;
        for count in [1, 256, 1024] {
            let ((rows, more), proof) =
                ext.execute_and_prove(|| window(&asset, Side::Buy, None, count).unwrap());
            let bytes = proof.encoded_size();
            assert_eq!(rows.len(), count);
            assert!(more && bytes > previous);
            previous = bytes;
            std::println!("{shape}, read {count} and a lookahead, {bytes} proof bytes");
        }
        let (_, proof) = ext.execute_and_prove(|| {
            let (makers, _) = window(&asset, Side::Buy, None, 256).unwrap();
            let closed: Vec<_> = makers.into_iter().map(|o| (o, 0)).collect();
            changes(&asset, Side::Buy, &closed, 1).unwrap();
            assert_eq!(counts(&asset).1, 1792);
        });
        std::println!(
            "{shape}, close 256 orders and update escrow and indexes, {} proof bytes",
            proof.encoded_size()
        );
    }
}

#[test]
fn first_quote_and_owned_order_lookup_with_a_longer_book() {
    let asset: AssetId = b"DEPTH".to_vec().try_into().unwrap();
    let mut ext = sp_io::TestExternalities::default();
    let mut already_inserted = 0;
    let mut small_proofs = None;
    for depth in [2_048u64, 32_768] {
        ext.execute_with(|| {
            for id in already_inserted + 1..=depth {
                let mut maker = [0; 32];
                maker[..8].copy_from_slice(&id.to_be_bytes());
                let order = Order {
                    owner: maker,
                    price: 32_769 - id,
                    id,
                    remaining: 1,
                };
                insert(&asset, Side::Buy, &order, 1).unwrap();
            }
            assert_eq!(counts(&asset).1, depth);
        });
        ext.commit_all().unwrap();
        let ((first, more), top_proof) =
            ext.execute_and_prove(|| window(&asset, Side::Buy, None, 1).unwrap());
        assert!(more);
        assert_eq!((first[0].id, first[0].price), (1, 32_768));
        let (row, owner_proof) = ext.execute_and_prove(|| {
            let mut maker = [0; 32];
            maker[..8].copy_from_slice(&depth.to_be_bytes());
            let (rows, more) = owned(&asset, &maker, None, 1).unwrap();
            assert!(!more);
            assert_eq!(rows[0], find(&asset, depth).unwrap());
            rows[0].1.clone()
        });
        assert_eq!(row.id, depth);
        let sizes = (top_proof.encoded_size(), owner_proof.encoded_size());
        if let Some((top, owner)) = small_proofs {
            // A sixteenfold longer tail should add trie branches, not a proof
            // proportional to every open order on the side.
            assert!(sizes.0 < 2 * top && sizes.1 < 2 * owner);
        }
        std::println!(
            "{depth} distinct bids: best quote {} proof bytes, owner's bottom quote {} proof bytes",
            sizes.0,
            sizes.1
        );
        small_proofs = Some(sizes);
        already_inserted = depth;
    }
}
