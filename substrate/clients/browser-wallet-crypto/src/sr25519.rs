use super::{buffer, compact_two, Blake2b, Digest, Sha384, BUFFER_BYTES, U32};
use bip39::{Language, Mnemonic};
use rand_chacha::ChaCha20Rng;
use rand_core::SeedableRng;
use schnorrkel::{
    context::attach_rng,
    derive::{ChainCode, Derivation},
    signing_context, ExpansionMode, MiniSecretKey, SecretKey,
};

fn with_io<T>(f: impl FnOnce(&mut [u8]) -> T) -> T {
    // The extension owns a fresh, import-free instance and its single scratch buffer.
    f(unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) })
}

#[no_mangle]
pub extern "C" fn mnemonic_entropy(len: usize) -> usize {
    with_io(|io| {
        if len > 256 {
            return 0;
        }
        let Some(phrase) = core::str::from_utf8(&io[..len]).ok() else {
            return 0;
        };
        let Ok(mnemonic) = Mnemonic::parse_in_normalized(Language::English, phrase) else {
            return 0;
        };
        let (entropy, size) = mnemonic.to_entropy_array();
        io[..size].copy_from_slice(&entropy[..size]);
        size
    })
}

#[no_mangle]
pub extern "C" fn sr_expand() {
    with_io(|io| {
        let seed = MiniSecretKey::from_bytes(&io[..32]).unwrap();
        io[..64].copy_from_slice(&seed.expand(ExpansionMode::Ed25519).to_bytes());
    });
}

#[no_mangle]
pub extern "C" fn sr_derive(len: usize, hard: bool) -> bool {
    with_io(|io| {
        if len == 0 || len > 512 {
            return false;
        }
        let Ok(secret) = SecretKey::from_bytes(&io[..64]) else {
            return false;
        };
        let name = &io[128..128 + len];
        let Ok(text) = core::str::from_utf8(name) else {
            return false;
        };
        // Substrate DeriveJunction::from uses SCALE(u64) for numeric junctions,
        // SCALE(str) otherwise, hashing encodings over 32 bytes with Blake2b-256.
        let mut code = [0; 32];
        if let Ok(n) = text.parse::<u64>() {
            code[..8].copy_from_slice(&n.to_le_bytes());
        } else {
            let mut encoded = [0; 514];
            let start = if len < 64 {
                encoded[0] = (len << 2) as u8;
                1
            } else {
                encoded[..2].copy_from_slice(&compact_two(len));
                2
            };
            encoded[start..start + len].copy_from_slice(name);
            let encoded = &encoded[..start + len];
            if encoded.len() > 32 {
                code.copy_from_slice(&Blake2b::<U32>::digest(encoded));
            } else {
                code[..encoded.len()].copy_from_slice(encoded);
            }
        }
        let code = ChainCode(code);
        let next = if hard {
            secret
                .hard_derive_mini_secret_key(Some(code), b"")
                .0
                .expand(ExpansionMode::Ed25519)
        } else {
            let rng = ChaCha20Rng::from_seed(io[64..96].try_into().unwrap());
            secret.derived_key_simple_rng(code, b"", rng).0
        };
        io[..64].copy_from_slice(&next.to_bytes());
        true
    })
}

#[no_mangle]
pub extern "C" fn sr_public() -> bool {
    with_io(|io| {
        let Ok(secret) = SecretKey::from_bytes(&io[..64]) else {
            return false;
        };
        io[..32].copy_from_slice(&secret.to_public().to_bytes());
        true
    })
}

#[no_mangle]
pub extern "C" fn sr_ledger_account() {
    with_io(|io| {
        let digest = Sha384::new()
            .chain_update(b"silt-sr25519-account-v16\0")
            .chain_update(&io[..32])
            .finalize();
        io[..32].copy_from_slice(&digest[..32]);
    });
}

pub(super) fn sign_transaction(io: &mut [u8], payload: &[u8]) -> usize {
    // The same domain-separated SCALE tuple as the native runtime. Neither a
    // Bittensor transfer nor a Silt ML-DSA message can be signed through here.
    const DOMAIN: &[u8] = b"silt-sdk/sr25519/account-action/v1";
    let Ok(secret) = SecretKey::from_bytes(&io[256..320]) else {
        return 0;
    };
    let pair = secret.to_keypair();
    let rng = ChaCha20Rng::from_seed(io[320..352].try_into().unwrap());
    let mut msg = [0; 210];
    let mut end = 1 + DOMAIN.len();
    msg[0] = (DOMAIN.len() << 2) as u8;
    msg[1..end].copy_from_slice(DOMAIN);
    msg[end..end + 32].copy_from_slice(&io[32..64]);
    end += 32;
    if payload.len() < 64 {
        msg[end] = (payload.len() << 2) as u8;
        end += 1;
    } else {
        msg[end..end + 2].copy_from_slice(&compact_two(payload.len()));
        end += 2;
    }
    msg[end..end + payload.len()].copy_from_slice(payload);
    end += payload.len();
    let signature = pair.sign(attach_rng(
        signing_context(b"substrate").bytes(&msg[..end]),
        rng,
    ));
    let xt = &mut io[64..];
    let tx_len = payload.len() + 1 + 32 + 2 + 64;
    xt[..2].copy_from_slice(&compact_two(tx_len + 3));
    xt[2..5].copy_from_slice(&[5, 2, 1]);
    let tx = &mut xt[5..5 + tx_len];
    let pos = payload.len();
    tx[..pos].copy_from_slice(payload);
    tx[pos] = 32 << 2;
    tx[pos + 1..pos + 33].copy_from_slice(&pair.public.to_bytes());
    tx[pos + 33..pos + 35].copy_from_slice(&compact_two(64));
    tx[pos + 35..].copy_from_slice(&signature.to_bytes());
    let tx_hash = Blake2b::<U32>::digest(tx);
    let xt_len = 5 + tx_len;
    let xt_hash = Blake2b::<U32>::digest(&xt[..xt_len]);
    io[..32].copy_from_slice(&tx_hash);
    io[32..64].copy_from_slice(&xt_hash);
    xt_len
}
