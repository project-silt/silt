// Historical backups need only identity verification, never classical signing.
use super::{buffer, Digest, Sha384, BUFFER_BYTES};
use schnorrkel::SecretKey;

fn with_io<T>(f: impl FnOnce(&mut [u8]) -> T) -> T {
    // The extension owns a fresh, import-free instance and its single scratch buffer.
    f(unsafe { core::slice::from_raw_parts_mut(buffer(), BUFFER_BYTES) })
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
