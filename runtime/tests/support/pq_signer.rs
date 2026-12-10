//! A fixed ML-DSA-65 test signer for the runtime integration tests. Silt accepts only
//! post-quantum signers (silt/NPOS.md 6.6), so tests that go through the transaction checks
//! sign with this instead of sr25519. Test keys only.
#![allow(dead_code, clippy::expect_used)]

use codec::Encode;
use node_subtensor_runtime::{Address, RuntimeCall, TxExtension, UncheckedExtrinsic};
use sp_runtime::traits::TransactionExtension;
use subtensor_hashed::mldsa;
use subtensor_runtime_common::{AccountId, Signature};

#[derive(Clone)]
pub struct PqKey {
    seed: [u8; 32],
    public_key: mldsa::PublicKeyBytes,
    descriptor: mldsa::Descriptor,
}

impl PqKey {
    /// The first off-curve fixed ML-DSA-65 key from seed `[identity; 32]`.
    pub fn new(identity: u8) -> Self {
        for attempt in 0u32..256 {
            let mut seed = [identity; 32];
            seed[..4].copy_from_slice(&attempt.to_le_bytes());
            let public_key = mldsa::public_key_from_seed(&seed).expect("public key");
            let descriptor = mldsa::Descriptor {
                version: mldsa::VERSION,
                algorithm: mldsa::FIXED_ALGORITHM,
                initial_commitment: mldsa::commitment(&public_key),
            };
            if mldsa::rejects_legacy_public_keys(&mldsa::account_id(&descriptor)) {
                return Self { seed, public_key, descriptor };
            }
        }
        panic!("no fixed ML-DSA-65 key")
    }

    pub fn account(&self) -> AccountId {
        AccountId::new(mldsa::account_id(&self.descriptor))
    }

    pub fn sign(&self, call: RuntimeCall, extra: TxExtension) -> UncheckedExtrinsic {
        let header = mldsa::Header {
            account: mldsa::account_id(&self.descriptor),
            version: mldsa::VERSION,
            algorithm: mldsa::FIXED_ALGORITHM,
            generation: 0,
            public_key: self.public_key,
            next_commitment: self.descriptor.initial_commitment,
        };
        let payload = (&call, &extra, extra.implicit().expect("implicit")).encode();
        let address = header.sign(&self.seed, &payload, &[0; 32]).expect("ML-DSA proof");
        UncheckedExtrinsic::new_signed(
            call,
            Address::Raw(address.encode()),
            Signature::Ed25519(sp_core::ed25519::Signature::from_raw(mldsa::CARRIER_SIGNATURE)),
            extra,
        )
    }
}
