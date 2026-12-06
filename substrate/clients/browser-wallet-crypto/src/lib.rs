#![no_std]

use blake2::{digest::consts::U32, Blake2b, Blake2b512};
use core::ptr::addr_of_mut;
use fips204::{
    ml_dsa_65,
    traits::{KeyGen, SerDes, Signer},
};
use sha2::{Digest, Sha384};
mod sr25519;

// The extension creates a fresh Wasm instance per operation and wipes its entire
// linear memory in a finally block, including this scratch buffer and the stack.
const BUFFER_BYTES: usize = 5_500;
static mut INPUT_OUTPUT: [u8; BUFFER_BYTES] = [0; BUFFER_BYTES];

#[no_mangle]
pub extern "C" fn buffer() -> *mut u8 {
    addr_of_mut!(INPUT_OUTPUT).cast()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    core::arch::wasm32::unreachable()
}

#[no_mangle]
pub extern "C" fn account_from_seed() {
    let mut seed = [0u8; 32];
    unsafe { core::ptr::copy_nonoverlapping(buffer(), seed.as_mut_ptr(), seed.len()) };
    let (public, _) = ml_dsa_65::KG::keygen_from_seed(&seed);
    // Silt consensus account_id hashes the canonical FIPS 204 public-key bytes.
    let account = Sha384::new()
        .chain_update(b"silt-ml-dsa-65-account-v9\0")
        .chain_update(public.into_bytes())
        .finalize();
    unsafe { core::ptr::copy_nonoverlapping(account.as_ptr(), buffer(), 32) };
}

fn checksum(payload: &[u8]) -> [u8; 2] {
    let sum = Blake2b512::new()
        .chain_update(b"SS58PRE")
        .chain_update(payload)
        .finalize();
    [sum[0], sum[1]]
}

#[no_mangle]
pub extern "C" fn encode_address() -> usize {
    let mut raw = [0u8; 35];
    raw[0] = 42;
    unsafe { core::ptr::copy_nonoverlapping(buffer(), raw[1..].as_mut_ptr(), 32) };
    let check = checksum(&raw[..33]);
    raw[33..].copy_from_slice(&check);
    let out = unsafe { core::slice::from_raw_parts_mut(buffer(), 64) };
    bs58::encode(raw).onto(out).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn decode_address(len: usize) -> bool {
    if len == 0 || len > 64 {
        return false;
    }
    let ascii = unsafe { core::slice::from_raw_parts(buffer(), len) };
    let mut raw = [0u8; 35];
    if bs58::decode(ascii).onto(&mut raw[..]) != Ok(35)
        || raw[0] != 42
        || raw[33..] != checksum(&raw[..33])
    {
        return false;
    }
    unsafe { core::ptr::copy_nonoverlapping(raw[1..].as_ptr(), buffer(), 32) };
    true
}

// SCALE's two-byte compact representation for lengths between 64 and 16,383.
fn compact_two(len: usize) -> [u8; 2] {
    (((len as u16) << 2) | 1).to_le_bytes()
}

#[no_mangle]
pub extern "C" fn sign_buy_plan(
    operation: u32,
    nonce: u64,
    bps: u32,
    price: u64,
    spend: u64,
    ticker_len: usize,
) -> usize {
    let io = unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) };
    if nonce == u64::MAX || ticker_len > 12 {
        return 0;
    }
    let ticker = &io[64..64 + ticker_len];
    let mut payload = [0u8; 63];
    payload[..8].copy_from_slice(&nonce.to_le_bytes());
    // sign() inserts a reviewed book fee in place of the native fee tag, when selected.
    payload[8..11].copy_from_slice(&[3, 0, 9]);
    let len = match operation {
        0 | 2 if (2..=12).contains(&ticker_len)
            && ticker[0].is_ascii_uppercase()
            && ticker
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && ticker != b"SILT"
            && (1..=10_000).contains(&bps)
            && price > 0
            && spend > 0 =>
        {
            payload[11] = operation as u8; // Configure or ConfigureAttendance
            payload[12] = (ticker_len << 2) as u8;
            let end = 13 + ticker_len;
            payload[13..end].copy_from_slice(ticker);
            payload[end..end + 2].copy_from_slice(&(bps as u16).to_le_bytes());
            payload[end + 2..end + 10].copy_from_slice(&price.to_le_bytes());
            payload[end + 10..end + 18].copy_from_slice(&spend.to_le_bytes());
            end + 18
        }
        1 if ticker_len == 0 && bps == 0 && price == 0 && spend == 0 => {
            payload[11] = 1; // Cancel
            12
        }
        _ => return 0,
    };
    sign(io, &payload[..len])
}

// Fixed menu of trades. No caller-supplied SCALE payload is accepted.
#[no_mangle]
pub extern "C" fn sign_trade(
    operation: u32,
    nonce: u64,
    amount: u64,
    price: u64,
    ticker_len: usize,
) -> usize {
    let io = unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) };
    if nonce == u64::MAX || !(2..=12).contains(&ticker_len) || amount == 0 {
        return 0;
    }
    let ticker = &io[64..64 + ticker_len];
    if !ticker[0].is_ascii_uppercase()
        || ticker == b"SILT"
        || !ticker
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return 0;
    }
    let variant = match (operation, price) {
        (0 | 4, 1..) => 5, // Immediate, with an exact minimum fill
        (1, 1..) => 7, // PassiveBuy
        (2, 1..) => 3, // PassiveSell
        (3, 0) => 1,   // Cancel
        _ => return 0,
    };
    let mut payload = [0u8; 63];
    payload[..8].copy_from_slice(&nonce.to_le_bytes());
    payload[8..13].copy_from_slice(&[3, 0, 1, variant, (ticker_len << 2) as u8]);
    let mut end = 13 + ticker_len;
    payload[13..end].copy_from_slice(ticker);
    if operation == 0 || operation == 4 {
        payload[end] = u8::from(operation == 4); // Side::Buy or Side::Sell
        end += 1;
    }
    payload[end..end + 8].copy_from_slice(&amount.to_le_bytes()); // quantity or order ID
    end += 8;
    if operation != 3 {
        payload[end..end + 8].copy_from_slice(&price.to_le_bytes());
        end += 8;
    }
    if operation == 0 || operation == 4 {
        payload[end..end + 8].copy_from_slice(&amount.to_le_bytes()); // min_fill = quantity
        end += 8;
    }
    sign(io, &payload[..end])
}

// Staking calls accept a single destination, exact amounts, or an explicit full exit.
// The account bytes start at offset 80, beyond the longest permitted ticker.
#[no_mangle]
pub extern "C" fn sign_stake(operation: u32, nonce: u64, amount: u64, ticker_len: usize) -> usize {
    let io = unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) };
    if nonce == u64::MAX || ticker_len > 12 {
        return 0;
    }
    let ticker = &io[64..64 + ticker_len];
    let mut payload = [0u8; 66];
    payload[..8].copy_from_slice(&nonce.to_le_bytes());
    let len = match operation {
        11 if ticker.is_empty() && amount == 0 && io[112] == 0 => {
            payload[8..11].copy_from_slice(&[3, 0, 11]); // Paid, Native, BondScpParticipation
            11
        }
        0 if ticker.is_empty() && amount > 0 => {
            payload[8] = 1; // Action::Nominate
            payload[9..17].copy_from_slice(&amount.to_le_bytes());
            payload[17] = 4; // one AccountId32
            payload[18..50].copy_from_slice(&io[80..112]);
            50
        }
        7 | 8 if ticker.is_empty() && amount == 0 => {
            // Stake::SetPayee; Free=0, Staked=1.
            payload[8..13].copy_from_slice(&[3, 0, 6, 8, (operation - 7) as u8]);
            13
        }
        9 | 10 if ticker.is_empty() && amount > 0 => {
            // Stake::NominateWithPayee, including the reviewed reward destination.
            payload[8..12].copy_from_slice(&[3, 0, 6, 9]);
            payload[12..20].copy_from_slice(&amount.to_le_bytes());
            payload[20] = 4;
            payload[21..53].copy_from_slice(&io[80..112]);
            payload[53] = (operation - 9) as u8;
            54
        }
        1 | 6 if ticker.is_empty() && amount > 0 => {
            let kind = if operation == 6 { 1 } else { 2 }; // Stake::{UnbondSelf, UnbondNomination}
            payload[8..12].copy_from_slice(&[3, 0, 6, kind]);
            payload[12..20].copy_from_slice(&amount.to_le_bytes());
            20
        }
        2 if ticker.is_empty() && amount == 0 => {
            payload[8..12].copy_from_slice(&[3, 0, 6, 3]); // Stake::Withdraw
            12
        }
        3..=5
            if (2..=12).contains(&ticker_len)
                && ticker[0].is_ascii_uppercase()
                && ticker != b"SILT"
                && ticker
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                && ((operation == 5) == (amount == 0)) =>
        {
            let var = if operation == 3 { 1 } else { 3 }; // Delegation::{Stake, Withdraw}
            payload[8..13].copy_from_slice(&[3, 0, 7, var, (ticker_len << 2) as u8]);
            let mut end = 13 + ticker_len;
            payload[13..end].copy_from_slice(ticker);
            payload[end..end + 32].copy_from_slice(&io[80..112]);
            end += 32;
            if operation != 3 {
                payload[end] = u8::from(operation == 4);
                end += 1;
            }
            if operation != 5 {
                payload[end..end + 8].copy_from_slice(&amount.to_le_bytes());
                end += 8;
            }
            end
        }
        _ => return 0,
    };
    sign(io, &payload[..len])
}

// Empty ticker selects native SILT. Both transfer forms use the Paid envelope
// so the same reviewed fee limits apply to either signing scheme.
#[no_mangle]
pub extern "C" fn sign_transfer(nonce: u64, amount: u64, ticker_len: usize) -> usize {
    if nonce == u64::MAX || amount == 0 || ticker_len > 12 {
        return 0;
    }
    let io = unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) };
    let mut payload = [0u8; 65];
    payload[..8].copy_from_slice(&nonce.to_le_bytes());
    payload[8..10].copy_from_slice(&[3, 0]); // Action::Paid, FeePayment::Native
    let pos = if ticker_len == 0 {
        payload[10] = 3; // EconomicCall::Transfer
        11
    } else {
        let ticker = &io[64..64 + ticker_len];
        if ticker_len < 2 || ticker == b"SILT" || !ticker[0].is_ascii_uppercase()
            || !ticker.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return 0;
        }
        payload[10..13].copy_from_slice(&[0, 1, (ticker_len << 2) as u8]); // Subnet::Transfer
        payload[13..13 + ticker_len].copy_from_slice(ticker);
        13 + ticker_len
    };
    payload[pos..pos + 32].copy_from_slice(&io[80..112]);
    payload[pos + 32..pos + 40].copy_from_slice(&amount.to_le_bytes());
    sign(io, &payload[..pos + 40])
}

// After the stake target (bytes 80..112), the wallet supplies a bounded fee selection.
// SCALE encodes BookFee as (asset, min_price, max_tokens, Some(max_change), valid_until).
// StakedBook additionally binds the validator and uses the proceeds of that exact withdrawal.
fn sign(io: &mut [u8], native_payload: &[u8]) -> usize {
    let mut funded_payload = [0u8; 140];
    let payload = match io[112] {
        0 => native_payload,
        kind @ (1 | 4) if native_payload.get(8..10) == Some(&[3, 0]) => {
            let ticker_len = io[113] as usize;
            if !(2..=12).contains(&ticker_len) {
                return 0;
            }
            let asset = &io[114..114 + ticker_len];
            if !asset[0].is_ascii_uppercase()
                || asset == b"SILT"
                || !asset
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                || io[126..134] == [0; 8]
                || io[134..142] == [0; 8]
                || io[150..154] == [0; 4]
            {
                return 0;
            }
            funded_payload[..9].copy_from_slice(&native_payload[..9]);
            funded_payload[9] = kind;
            let mut pos = 10;
            if kind == 4 {
                if native_payload.get(10..12) != Some(&[7, 3])
                    || native_payload.get(12) != Some(&((ticker_len << 2) as u8))
                    || native_payload.get(13..13 + ticker_len) != Some(asset)
                {
                    return 0;
                }
                funded_payload[pos..pos + 32].copy_from_slice(&io[80..112]);
                pos += 32;
            }
            funded_payload[pos] = (ticker_len << 2) as u8;
            pos += 1;
            funded_payload[pos..pos + ticker_len].copy_from_slice(asset);
            pos += ticker_len;
            funded_payload[pos..pos + 16].copy_from_slice(&io[126..142]);
            pos += 16;
            funded_payload[pos] = 1; // Some(max_change)
            pos += 1;
            funded_payload[pos..pos + 12].copy_from_slice(&io[142..154]);
            pos += 12;
            let call = &native_payload[10..];
            let end = pos + call.len();
            funded_payload[pos..end].copy_from_slice(call);
            &funded_payload[..end]
        }
        _ => return 0,
    };
    if io[154] != 0 {
        return 0;
    }
    let len = payload.len();
    // Sign the native signer's SCALE tuple (genesis, byte slice of nonce + action).
    let mut message = [0u8; 174];
    message[..32].copy_from_slice(&io[32..64]);
    let start = if len < 64 {
        message[32] = (len << 2) as u8;
        33
    } else {
        message[32..34].copy_from_slice(&compact_two(len));
        34
    };
    message[start..start + len].copy_from_slice(payload);
    let seed: &[u8; 32] = io[..32].try_into().unwrap();
    let (public, secret) = ml_dsa_65::KG::keygen_from_seed(seed);
    let Ok(sig) = secret.try_sign_with_seed(
        &[0; 32],
        &message[..start + len],
        b"silt-sdk-localnet-v1/action",
    ) else {
        return 0;
    };
    let pk = public.into_bytes();
    // Result: tx ID, extrinsic hash, then the SDK v11 bare submit extrinsic.
    let xt = &mut io[64..];
    let tx_len = len + 2 + pk.len() + 2 + sig.len();
    xt[..2].copy_from_slice(&compact_two(tx_len + 3));
    xt[2..5].copy_from_slice(&[5, 2, 1]); // bare v5, SiltTransactions, submit
    let tx = &mut xt[5..5 + tx_len];
    tx[..len].copy_from_slice(&payload[..len]);
    tx[len..len + 2].copy_from_slice(&compact_two(pk.len()));
    let pk_end = len + 2 + pk.len();
    tx[len + 2..pk_end].copy_from_slice(&pk);
    tx[pk_end..pk_end + 2].copy_from_slice(&compact_two(sig.len()));
    tx[pk_end + 2..].copy_from_slice(&sig);
    let tx_hash = Blake2b::<U32>::digest(tx);
    let xt_len = 5 + tx_len;
    let xt_hash = Blake2b::<U32>::digest(&xt[..xt_len]);
    io[..32].copy_from_slice(&tx_hash);
    io[32..64].copy_from_slice(&xt_hash);
    xt_len
}
