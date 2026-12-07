//! Decode one page of SDK storage for the independent custody audit.
//! This executable uses Silt's SCALE types. Supply arithmetic is performed by the caller.
use codec::{Compact, Decode, DecodeAll};
use serde_json::{json, Value};
use silt_runtime::{
    delegation::{Member, Validator},
    market::{Book, Order, Side},
    reward_buy::Plan,
    services::{Offer, Purchase},
    subnets::{AssetId, Subnet},
    Account, NativeHoldings,
};
use sp_crypto_hashing::{blake2_128, twox_128, twox_64};
use std::{collections::BTreeMap, env, io};

const STORES: &[&str] = &[
    "Silt.PowIssued",
    "Silt.PosIssued",
    "Silt.NativeBurned",
    "Silt.TerminalPow",
    "Silt.Free",
    "Silt.Bonds",
    "Silt.Nominees",
    "Silt.Immature",
    "SiltTransactions.NativeTotals",
    "SiltStake.Unlocking",
    "SiltStake.UnlockTotal",
    "SiltMarket.NativeEscrow",
    "SiltMarket.Books",
    "SiltMarket.BookState",
    "SiltMarket.OrderPages",
    "SiltMarket.ById",
    "SiltMarket.ByOwner",
    "SiltSubnets.Networks",
    "SiltSubnets.Burned",
    "SiltSubnets.Holdings",
    "SiltServices.Sponsors",
    "SiltServices.Purchases",
    "SiltServices.Offers",
    "SiltServices.Escrow",
    "SiltEconomy.Grants",
    "SiltEconomy.GrantEscrow",
    "SiltDelegation.Pools",
    "SiltDelegation.Members",
    "SiltDelegation.TotalStaked",
    "SiltDelegation.ExitAdvances",
    "SiltDelegation.Exits",
    "SiltDelegation.ExitBounds",
    "SiltDelegation.ExitShares",
    "SiltDelegation.ValidatorExitShares",
    "SiltRewardBuy.Plans",
    "SiltRewardBuy.Escrow",
    "SiltRewardBuy.Queue",
    "SiltRewardBuy.Head",
    "SiltRewardBuy.Tail",
];
const MEMBER_SHARES_V2: &str = "SiltDelegation.MemberSharesV2";
const GRANT_RESERVES: &str = "SiltEconomy.GrantReserves";
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn prefix(store: &str) -> Vec<u8> {
    let (module, item) = store.split_once('.').expect("qualified storage name");
    [twox_128(module.as_bytes()), twox_128(item.as_bytes())].concat()
}
fn concat_key<T: Decode>(encoded: &mut &[u8]) -> Result<T> {
    let (hash, mut bytes) = encoded.split_at_checked(16).ok_or("short map key")?;
    let raw = bytes;
    let value = T::decode(&mut bytes)?;
    if hash != blake2_128(&raw[..raw.len() - bytes.len()]) {
        return Err("invalid map key hash".into());
    }
    *encoded = bytes;
    Ok(value)
}
fn named_key(encoded: &mut &[u8]) -> Result<String> {
    Ok(std::str::from_utf8(&concat_key::<AssetId>(encoded)?)?.to_owned())
}
fn raw(s: &str) -> Result<Vec<u8>> {
    Ok(hex::decode(
        s.strip_prefix("0x").ok_or("expected hex data")?,
    )?)
}
fn decode(store: &str, mut key: &[u8], mut data: &[u8], v11: bool) -> Result<Value> {
    let result = match store {
        "Silt.TerminalPow" => json!(format!(
            "0x{}",
            hex::encode(<[u8; 32]>::decode_all(&mut data)?)
        )),
        // Pre-release SDK states kept only the four amounts. Keep them auditable
        // even after the runtime added funded-position counts for election weights.
        "SiltTransactions.NativeTotals" if data.len() == 4 * 8 => {
            json!(<[u64; 4]>::decode_all(&mut data)?)
        }
        "SiltTransactions.NativeTotals" => {
            let totals = NativeHoldings::decode_all(&mut data)?;
            json!({
                "amounts": [totals.free, totals.bonds, totals.nominations, totals.immature],
                "candidates": totals.candidates, "nominators": totals.nominators,
            })
        }
        "Silt.Nominees" => json!(<(u64, Vec<Account>)>::decode_all(&mut data)?.0),
        "Silt.Immature" => json!(<(Account, u64)>::decode_all(&mut data)?.1),
        "SiltStake.Unlocking" => json!(Vec::<(u32, u64)>::decode_all(&mut data)?
            .into_iter()
            .map(|v| v.1)
            .collect::<Vec<_>>()),
        "SiltEconomy.Grants" => {
            <([u8; 32], u32)>::decode_all(&mut data)?;
            json!(1)
        }
        "SiltSubnets.Networks" => {
            let id = named_key(&mut key)?;
            let s = Subnet::decode_all(&mut data)?;
            json!([
                id,
                s.born,
                s.issued,
                s.lot_size,
                s.active.as_ref().map_or(0, |t| t.bounty),
                s.active.as_ref().map_or(0, |t| t.review_escrow)
            ])
        }
        "SiltMarket.BookState" => {
            let asset = named_key(&mut key)?;
            let (last_id, bids, asks, ask_escrow) = <(u64, u64, u64, u64)>::decode_all(&mut data)?;
            json!([asset, last_id, bids, asks, ask_escrow])
        }
        "SiltMarket.OrderPages" => {
            let (asset, side) = concat_key::<(AssetId, Side)>(&mut key)?;
            let suffix = <[u8; 16]>::decode(&mut key)?;
            let ordered = u64::from_be_bytes(suffix[..8].try_into()?);
            let price = match side {
                Side::Buy => !ordered,
                Side::Sell => ordered,
            };
            let bucket = u64::from_be_bytes(suffix[8..].try_into()?);
            let count = codec::Compact::<u32>::decode(&mut &data[..])?.0;
            if !(1..=32).contains(&count) {
                return Err("invalid order page size".into());
            }
            let rows = Vec::<Order>::decode_all(&mut data)?
                .into_iter()
                .map(|order| {
                    (
                        order.id,
                        hex::encode(order.owner),
                        order.price,
                        order.remaining,
                    )
                })
                .collect::<Vec<_>>();
            json!([std::str::from_utf8(&asset)?, side, price, bucket, rows])
        }
        "SiltMarket.ById" => {
            let asset = named_key(&mut key)?;
            let id = u64::from_be_bytes(<[u8; 8]>::decode(&mut key)?);
            let (side, price) = <(Side, u64)>::decode_all(&mut data)?;
            json!([asset, id, side, price])
        }
        "SiltMarket.ByOwner" => {
            let (asset, owner) = concat_key::<(AssetId, Account)>(&mut key)?;
            let id = u64::from_be_bytes(<[u8; 8]>::decode(&mut key)?);
            let (side, price) = <(Side, u64)>::decode_all(&mut data)?;
            json!([
                std::str::from_utf8(&asset)?,
                hex::encode(owner),
                id,
                side,
                price
            ])
        }
        "SiltMarket.Books" => {
            let id = named_key(&mut key)?;
            let book = Book::decode_all(&mut data)?;
            if v11 {
                if !key.is_empty() {
                    return Err("unexpected suffix in market book key".into());
                }
                let orders = |rows: &[silt_runtime::market::Order]| {
                    rows.iter()
                        .map(|row| (row.remaining, row.price, row.id))
                        .collect::<Vec<_>>()
                };
                return Ok(json!([
                    id,
                    book.last_id,
                    orders(&book.bids),
                    orders(&book.asks)
                ]));
            }
            let bids: Vec<_> = book.bids.iter().map(|o| (o.remaining, o.price)).collect();
            let asks: Vec<_> = book.asks.iter().map(|o| o.remaining).collect();
            json!([id, bids, asks])
        }
        "SiltSubnets.Holdings" | "SiltServices.Escrow" => {
            let id = named_key(&mut key)?;
            json!([id, u64::decode_all(&mut data)?])
        }
        "SiltServices.Offers" => json!(Offer::decode_all(&mut data)?.sponsorship),
        "SiltServices.Purchases" => {
            let p = Purchase::decode_all(&mut data)?;
            json!([std::str::from_utf8(&p.asset)?, p.price, p.refund_fee])
        }
        "SiltDelegation.Pools" => {
            let asset = named_key(&mut key)?;
            let validator = concat_key::<Account>(&mut key)?;
            let pool = Validator::decode_all(&mut data)?;
            json!([
                asset,
                hex::encode(validator),
                pool.stake,
                pool.shares.to_string()
            ])
        }
        "SiltDelegation.Members" | MEMBER_SHARES_V2 => {
            let asset = named_key(&mut key)?;
            let (validator, holder) = concat_key::<(Account, Account)>(&mut key)?;
            let shares = if store == MEMBER_SHARES_V2 {
                let (shares, _, _) = <(Compact<u128>, Compact<u128>, Compact<u128>)>::decode_all(&mut data)?;
                shares.0
            } else {
                Member::decode_all(&mut data)?.shares
            };
            json!([
                asset,
                hex::encode(validator),
                hex::encode(holder),
                shares.to_string()
            ])
        }
        "SiltSubnets.Burned" | "SiltDelegation.TotalStaked" | "SiltDelegation.ExitAdvances" => {
            let asset = named_key(&mut key)?;
            json!([asset, u64::decode_all(&mut data)?])
        }
        "SiltDelegation.Exits" => {
            let asset = named_key(&mut key)?;
            let (hash, raw_index) = key.split_at_checked(8).ok_or("short withdrawal index")?;
            let index = u64::decode_all(&mut &*raw_index)?;
            if hash != twox_64(raw_index) {
                return Err("invalid withdrawal queue index hash".into());
            }
            key = &[];
            let (height, validator, holder, shares, advanced, value_at_exit) =
                <(u32, Account, Account, u128, u64, u64)>::decode_all(&mut data)?;
            json!([
                asset,
                index,
                height,
                hex::encode(validator),
                hex::encode(holder),
                shares.to_string(),
                advanced,
                value_at_exit
            ])
        }
        "SiltDelegation.ExitBounds" => {
            let asset = named_key(&mut key)?;
            let (first, end) = <(u64, u64)>::decode_all(&mut data)?;
            json!([asset, first, end])
        }
        "SiltDelegation.ExitShares" => {
            let asset = named_key(&mut key)?;
            let (validator, holder) = concat_key::<(Account, Account)>(&mut key)?;
            json!([
                asset,
                hex::encode(validator),
                hex::encode(holder),
                u128::decode_all(&mut data)?.to_string()
            ])
        }
        "SiltDelegation.ValidatorExitShares" => {
            let asset = named_key(&mut key)?;
            let validator = concat_key::<Account>(&mut key)?;
            json!([
                asset,
                hex::encode(validator),
                u128::decode_all(&mut data)?.to_string()
            ])
        }
        "SiltRewardBuy.Plans" => {
            let owner = concat_key::<Account>(&mut key)?;
            let plan = Plan::decode_all(&mut data)?;
            json!([
                hex::encode(owner),
                std::str::from_utf8(&plan.asset)?,
                plan.bps,
                plan.max_price,
                plan.max_spend,
                plan.pending,
                plan.carry,
                plan.next_execution
            ])
        }
        "SiltRewardBuy.Queue" => {
            let owner = concat_key::<Account>(&mut key)?;
            let (previous, next) = <(Option<Account>, Option<Account>)>::decode_all(&mut data)?;
            json!([
                hex::encode(owner),
                previous.map(hex::encode),
                next.map(hex::encode)
            ])
        }
        "SiltRewardBuy.Head" | "SiltRewardBuy.Tail" => {
            json!(hex::encode(Account::decode_all(&mut data)?))
        }
        _ => json!(u64::decode_all(&mut data)?),
    };
    if (store.starts_with("SiltRewardBuy.")
        || store.starts_with("SiltDelegation.")
        || store.starts_with("SiltMarket.")
        || store == "SiltSubnets.Burned")
        && !key.is_empty()
    {
        return Err("unexpected suffix in custody storage key".into());
    }
    Ok(result)
}

fn grant_row(store: &str, mut key: &[u8], mut data: &[u8]) -> Result<Value> {
    let (sponsor, worker, nonce) = concat_key::<(Account, Account, u64)>(&mut key)?;
    if !key.is_empty() {
        return Err("unexpected fee grant key suffix".into());
    }
    let id = json!([hex::encode(sponsor), hex::encode(worker), nonce]);
    if store == GRANT_RESERVES {
        return Ok(json!([id, u64::decode_all(&mut data)?]));
    }
    <([u8; 32], u32)>::decode_all(&mut data)?;
    Ok(id)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["prefixes"] || args == ["prefixes-v25"] || args == ["prefixes-v38"] {
        let keys: BTreeMap<_, _> = STORES
            .iter()
            .copied()
            .chain((args[0] != "prefixes").then_some(MEMBER_SHARES_V2))
            .chain((args[0] == "prefixes-v38").then_some(GRANT_RESERVES))
            .map(|k| (k, format!("0x{}", hex::encode(prefix(k)))))
            .collect();
        println!("{}", serde_json::to_string(&keys)?);
        return Ok(());
    }
    if args.len() != 2
        || !matches!(args[0].as_str(), "decode" | "decode-v11" | "decode-v38")
        || !(STORES.contains(&args[1].as_str()) || args[1] == MEMBER_SHARES_V2
            || (args[0] == "decode-v38" && args[1] == GRANT_RESERVES))
    {
        return Err("expected a supported prefixes or decode command and storage layout".into());
    }
    let store = &args[1];
    let p = prefix(store);
    let rows: Vec<(String, String)> = serde_json::from_reader(io::stdin().lock())?;
    if rows.len() > 128 {
        return Err("expected at most 128 storage rows".into());
    }
    let values = rows
        .iter()
        .map(|(key, value)| {
            let key = raw(key)?;
            let suffix = key
                .strip_prefix(p.as_slice())
                .ok_or("incorrect storage prefix")?;
            let data = raw(value)?;
            if args[0] == "decode-v38" && (store == "SiltEconomy.Grants" || store == GRANT_RESERVES) {
                return grant_row(store, suffix, &data);
            }
            decode(store, suffix, &data, args[0] != "decode")
        })
        .collect::<Result<Vec<_>>>()?;
    println!("{}", serde_json::to_string(&values)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::Encode;

    fn concat(value: impl Encode) -> Vec<u8> {
        let encoded = value.encode();
        [blake2_128(&encoded).as_slice(), encoded.as_slice()].concat()
    }

    #[test]
    fn explicit_grant_reserves_use_the_same_validated_key_as_legacy_grants() {
        let key = concat(([1u8; 32], [2u8; 32], 7u64));
        let grant = ([3u8; 32], 42u32).encode();
        let reserve = 100_000u64.encode();
        let id = grant_row("SiltEconomy.Grants", &key, &grant).unwrap();
        assert_eq!(grant_row(GRANT_RESERVES, &key, &reserve).unwrap(), json!([id, 100_000]));
        let mut bad_key = key.clone();
        bad_key[0] ^= 1;
        assert!(grant_row(GRANT_RESERVES, &bad_key, &reserve).is_err());
        assert!(grant_row(GRANT_RESERVES, &key, &reserve[1..]).is_err());
    }

    #[test]
    fn subnet_burn_decoder_requires_exact_asset_key_and_grain_amount() {
        let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
        let mut key = concat(asset);
        let amount = 820_000_000u64.encode();
        assert_eq!(
            decode("SiltSubnets.Burned", &key, &amount, true).unwrap(),
            json!(["VECTOR", 820_000_000])
        );
        assert!(decode("SiltSubnets.Burned", &key, &amount[..7], true).is_err());
        key.push(0);
        assert!(decode("SiltSubnets.Burned", &key, &amount, true).is_err());
    }

    #[test]
    fn early_exit_decoder_authenticates_the_asset_and_fifo_index() {
        let asset: AssetId = b"GAMMA".to_vec().try_into().unwrap();
        let index = 7u64.encode();
        let mut key = [concat(&asset), twox_64(&index).to_vec(), index].concat();
        let data = (19u32, [1u8; 32], [2u8; 32], 1u128 << 64, 17u64, 17u64).encode();
        assert_eq!(
            decode("SiltDelegation.Exits", &key, &data, true).unwrap(),
            json!([
                "GAMMA",
                7,
                19,
                hex::encode([1; 32]),
                hex::encode([2; 32]),
                (1u128 << 64).to_string(),
                17,
                17
            ])
        );
        let changed = concat(&asset).len();
        key[changed] ^= 1;
        assert!(decode("SiltDelegation.Exits", &key, &data, true).is_err());
    }

    #[test]
    fn compact_stake_members_preserve_u128_and_require_the_full_record() {
        let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
        let validator = [1u8; 32];
        let holder = [2u8; 32];
        let key = [concat(&asset), concat((validator, holder))].concat();
        let data = (Compact(u128::MAX), Compact(8_000u128), Compact(1u128)).encode();
        assert_eq!(decode(MEMBER_SHARES_V2, &key, &data, true).unwrap(),
            json!(["VEC", hex::encode(validator), hex::encode(holder), u128::MAX.to_string()]));
        assert!(decode(MEMBER_SHARES_V2, &key, &data[..data.len()-1], true).is_err());
    }

    #[test]
    fn v11_delegation_and_reward_plan_preserve_exact_values_and_verify_key_hashes() {
        let asset: AssetId = b"VEC".to_vec().try_into().unwrap();
        let owner = [1u8; 32];
        let validator = [2u8; 32];
        let mut key = [concat(&asset), concat((validator, owner))].concat();
        let member = Member {
            shares: 10u128 << 64,
            deposited: 10,
            withdrawn: 0,
        };
        assert_eq!(
            decode("SiltDelegation.Members", &key, &member.encode(), true).unwrap(),
            json!([
                "VEC",
                hex::encode(validator),
                hex::encode(owner),
                (10u128 << 64).to_string()
            ])
        );
        key[0] ^= 1;
        assert!(decode("SiltDelegation.Members", &key, &member.encode(), true).is_err());
        let plan = Plan {
            asset,
            bps: 1000,
            max_price: 7,
            max_spend: 5,
            pending: 4,
            carry: 900,
            next_execution: Some(30_000),
            last: None,
        };
        assert_eq!(
            decode("SiltRewardBuy.Plans", &concat(owner), &plan.encode(), true).unwrap(),
            json!([hex::encode(owner), "VEC", 1000, 7, 5, 4, 900, 30_000])
        );
    }

    #[test]
    fn decode_both_sdk_custody_layouts_and_reject_truncation() {
        let store = "SiltTransactions.NativeTotals";
        let old = [28u64, 5, 9, 2].encode();
        assert_eq!(
            decode(store, &[], &old, false).unwrap(),
            json!([28, 5, 9, 2])
        );
        let totals = NativeHoldings {
            candidates: 1,
            nominators: 2,
            free: 28,
            bonds: 5,
            nominations: 9,
            immature: 2,
        }
        .encode();
        assert_eq!(
            decode(store, &[], &totals, false).unwrap(),
            json!({"amounts": [28, 5, 9, 2], "candidates": 1, "nominators": 2})
        );
        assert!(decode(store, &[], &totals[..47], false).is_err());
    }
}
