//! Decode one page of SDK storage for the independent custody audit.
//! This executable uses Silt's SCALE types. Supply arithmetic is performed by the caller.
use codec::{Decode, DecodeAll};
use serde_json::{json, Value};
use silt_runtime::{
    market::Book,
    services::{Offer, Purchase},
    subnets::{AssetId, Subnet},
    Account, NativeHoldings,
};
use sp_crypto_hashing::{blake2_128, twox_128};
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
    "SiltSubnets.Networks",
    "SiltSubnets.Holdings",
    "SiltServices.Sponsors",
    "SiltServices.Purchases",
    "SiltServices.Offers",
    "SiltServices.Escrow",
    "SiltEconomy.Grants",
    "SiltEconomy.GrantEscrow",
];
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn prefix(store: &str) -> Vec<u8> {
    let (module, item) = store.split_once('.').expect("qualified storage name");
    [twox_128(module.as_bytes()), twox_128(item.as_bytes())].concat()
}
fn named_key(encoded: &mut &[u8]) -> Result<String> {
    let (hash, mut bytes) = encoded.split_at_checked(16).ok_or("short asset key")?;
    let raw = bytes;
    let id = AssetId::decode(&mut bytes)?;
    if hash != blake2_128(&raw[..raw.len() - bytes.len()]) {
        return Err("invalid asset key hash".into());
    }
    *encoded = bytes;
    Ok(std::str::from_utf8(&id)?.to_owned())
}
fn raw(s: &str) -> Result<Vec<u8>> {
    Ok(hex::decode(
        s.strip_prefix("0x").ok_or("expected hex data")?,
    )?)
}
fn decode(store: &str, mut key: &[u8], mut data: &[u8]) -> Result<Value> {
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
        "SiltMarket.Books" => {
            let id = named_key(&mut key)?;
            let book = Book::decode_all(&mut data)?;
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
        _ => json!(u64::decode_all(&mut data)?),
    };
    Ok(result)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["prefixes"] {
        let keys: BTreeMap<_, _> = STORES
            .iter()
            .map(|&k| (k, format!("0x{}", hex::encode(prefix(k)))))
            .collect();
        println!("{}", serde_json::to_string(&keys)?);
        return Ok(());
    }
    if args.len() != 2 || args[0] != "decode" || !STORES.contains(&args[1].as_str()) {
        return Err("expected prefixes or decode <store>".into());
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
            decode(store, suffix, &raw(value)?)
        })
        .collect::<Result<Vec<_>>>()?;
    println!("{}", serde_json::to_string(&values)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::Encode;

    #[test]
    fn decode_both_sdk_custody_layouts_and_reject_truncation() {
        let store = "SiltTransactions.NativeTotals";
        let old = [28u64, 5, 9, 2].encode();
        assert_eq!(decode(store, &[], &old).unwrap(), json!([28, 5, 9, 2]));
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
            decode(store, &[], &totals).unwrap(),
            json!({"amounts": [28, 5, 9, 2], "candidates": 1, "nominators": 2})
        );
        assert!(decode(store, &[], &totals[..47]).is_err());
    }
}
