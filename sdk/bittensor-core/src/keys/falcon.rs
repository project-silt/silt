//! Falcon backend dispatch for the shared descriptor-based wallet implementation.
//! Recovery domains and the seeded backend are protocol, not implementation details.
use codec::Encode;
use subtensor_hashed::{falcon, mldsa};

use super::{crypto_err, Keypair};
use crate::error::CoreError;

pub(super) fn public_key(profile: u8, seed: &[u8; 32]) -> Result<Vec<u8>, CoreError> {
    if falcon::is_account_profile(profile) {
        falcon::public_key_from_seed(profile, seed).map_err(crypto_err)
    } else {
        mldsa::public_key_from_seed(seed)
            .map(|key| key.to_vec())
            .map_err(crypto_err)
    }
}

pub(super) fn commitment(profile: u8, public: &[u8]) -> Result<[u8; 64], CoreError> {
    if falcon::is_account_profile(profile) {
        falcon::commitment(profile, public).map_err(crypto_err)
    } else {
        let public = public
            .try_into()
            .map_err(|_| crypto_err("invalid ML-DSA public key length"))?;
        Ok(mldsa::commitment(public))
    }
}

impl Keypair {
    /// Active transaction public key, with the width selected by the wallet profile.
    pub fn pq_public_key(&self) -> Result<Vec<u8>, CoreError> {
        let key = self.mldsa()?;
        public_key(
            key.descriptor.algorithm,
            &*key.seed_at(super::ROLE_TRANSACTION, key.generation)?,
        )
    }

    pub(super) fn sign_falcon(
        &self,
        payload: &[u8],
        random: &[u8; 32],
    ) -> Result<Vec<u8>, CoreError> {
        let key = self.mldsa()?;
        let seed = key.seed_at(super::ROLE_TRANSACTION, key.generation)?;
        let header = falcon::Header {
            account: key.account_id(),
            version: falcon::VERSION,
            algorithm: key.descriptor.algorithm,
            generation: key.generation,
            public_key: public_key(key.descriptor.algorithm, &seed)?,
            next_commitment: self.mldsa_next_commitment()?,
        };
        Ok(header
            .sign(&seed, payload, random)
            .map_err(crypto_err)?
            .encode())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::keys::{
        account_crypto_type, decode_hashed_receiving_address, is_fixed_pq_crypto,
        verify_mldsa_authorization, CRYPTO_FALCON1024, CRYPTO_FALCON1024_HASHED, CRYPTO_FALCON512,
        CRYPTO_FALCON512_HASHED,
    };

    const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";
    const MODES: [u8; 4] = [
        CRYPTO_FALCON512,
        CRYPTO_FALCON512_HASHED,
        CRYPTO_FALCON1024,
        CRYPTO_FALCON1024_HASHED,
    ];

    #[test]
    fn falcon_profiles_restore_sign_and_keep_permanent_addresses() {
        let mut identities = Vec::new();
        for crypto in MODES {
            let key = Keypair::from_mnemonic(PHRASE, crypto, None).unwrap();
            assert!(!identities.contains(&key.public_key_bytes()));
            identities.push(key.public_key_bytes());
            let fixed = is_fixed_pq_crypto(crypto);
            let generation = if fixed { 0 } else { 7 };
            let active = key.at_generation(generation).unwrap();
            assert_eq!(active.public_key_bytes(), key.public_key_bytes());
            assert_eq!(
                key.account_type(),
                if fixed { "standard" } else { "hashed" }
            );
            assert_eq!(
                account_crypto_type(crypto, Some(key.account_type())).unwrap(),
                crypto
            );
            let restored = Keypair::from_seed(key.seed_bytes().unwrap(), crypto)
                .unwrap()
                .at_generation(generation)
                .unwrap();
            assert_eq!(
                restored.authorization_descriptor().unwrap(),
                active.authorization_descriptor().unwrap()
            );
            assert_eq!(
                restored.authorization_current_commitment().unwrap(),
                active.authorization_current_commitment().unwrap()
            );
            if fixed {
                // Every v2 account has a silt_ address (Lee, Dec 11); it pays the 5… account.
                let address = key.hashed_receiving_address().unwrap();
                assert!(address.starts_with("silt_") && address.len() == 104);
                assert_eq!(
                    decode_hashed_receiving_address(&address).unwrap(),
                    key.authorization_descriptor().unwrap()
                );
                assert_eq!(
                    crate::keys::silt_address_to_ss58(&address).unwrap(),
                    key.ss58_address()
                );
                assert!(mldsa::rejects_legacy_public_keys(&key.public_key_bytes()));
                assert!(key.at_generation(1).is_err());
                assert_eq!(
                    key.mldsa_current_commitment().unwrap(),
                    key.mldsa_next_commitment().unwrap()
                );
            } else {
                assert_eq!(
                    decode_hashed_receiving_address(&key.hashed_receiving_address().unwrap())
                        .unwrap(),
                    key.authorization_descriptor().unwrap()
                );
                assert_eq!(
                    active.hashed_receiving_address().unwrap(),
                    key.hashed_receiving_address().unwrap()
                );
                assert_ne!(
                    active.mldsa_current_commitment().unwrap(),
                    active.mldsa_next_commitment().unwrap()
                );
            }
            let payload = b"chain/call/nonce/era/metadata";
            let proof = active.sign_mldsa(payload).unwrap();
            assert_eq!(
                proof.len(),
                falcon::proof_len(active.mldsa_profile().unwrap()).unwrap()
            );
            let verify = |bytes: &[u8], message: &[u8], gen| {
                verify_mldsa_authorization(
                    bytes,
                    message,
                    &active.mldsa_descriptor().unwrap(),
                    gen,
                    &active.mldsa_current_commitment().unwrap(),
                )
                .unwrap()
            };
            assert!(verify(&proof, payload, generation));
            assert!(!verify(&proof, b"different call", generation));
            assert!(!verify(&proof, payload, generation + 1));
            let mut wrong_profile = proof.clone();
            wrong_profile[33] ^= 1;
            assert!(!verify(&wrong_profile, payload, generation));
            let mut trailing = proof.clone();
            trailing.push(0);
            assert!(!verify(&trailing, payload, generation));
            assert!(key.public_only().unwrap().sign_mldsa(payload).is_err());
            assert!(Keypair::from_uri("//Alice", crypto).is_err());
            assert!(Keypair::from_mnemonic("abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about", crypto, None).is_err());
        }
    }

    #[cfg(feature = "host")]
    #[test]
    fn falcon_keyfiles_bind_crypto_mode_descriptor_and_seed() {
        use crate::keyfiles::{
            deserialize_keypair_from_keyfile_data, serialized_keypair_to_keyfile_data,
        };
        for crypto in MODES {
            let key = Keypair::from_seed(&[31; 32], crypto).unwrap();
            for wallet in [key.public_only().unwrap(), key] {
                let encoded = serialized_keypair_to_keyfile_data(&wallet).unwrap();
                let restored = deserialize_keypair_from_keyfile_data(&encoded).unwrap();
                assert_eq!(wallet.public_key_bytes(), restored.public_key_bytes());
                assert_eq!(wallet.crypto_type(), restored.crypto_type());
                let mut json: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
                json["cryptoType"] = serde_json::json!(crypto.to_string());
                assert!(
                    deserialize_keypair_from_keyfile_data(&serde_json::to_vec(&json).unwrap())
                        .is_ok()
                );
                json["cryptoType"] = serde_json::json!(if crypto == CRYPTO_FALCON512 {
                    CRYPTO_FALCON512_HASHED
                } else {
                    CRYPTO_FALCON512
                });
                assert!(
                    deserialize_keypair_from_keyfile_data(&serde_json::to_vec(&json).unwrap())
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn falcon_recovery_vectors() {
        // Immutable recovery contract for the public all-zero-entropy BIP39 fixture.
        // These literals deliberately survive backend upgrades and optimizations.
        for (crypto, descriptor, address, current, next) in [
            (9, "02078f2b23e94e6df059ea536e0fdae2fd520e7dee07e41ffb4a43529484a20c955e54dd9864fe201004c72723ed3dda6f16b8cb3e68f61383fcdcf200fda3274832", "5Fnkm7gF7M2UjMpQSh2ZbFcRRNus4ycuwHTJCL8PvAJFztTx", "8f2b23e94e6df059ea536e0fdae2fd520e7dee07e41ffb4a43529484a20c955e54dd9864fe201004c72723ed3dda6f16b8cb3e68f61383fcdcf200fda3274832", "8f2b23e94e6df059ea536e0fdae2fd520e7dee07e41ffb4a43529484a20c955e54dd9864fe201004c72723ed3dda6f16b8cb3e68f61383fcdcf200fda3274832"),
            (10, "020633ecfdeebca18316d22b531bef7d76eadc674eb645d4dc1ff7bf6a7fa130956a5e20ea2aaed00a97804cc3c81cf755bfceefac40daeb67044037f030042ca4b7", "5Dp9qYZ1MxNJmYWUPf8E5gxC5tgvbnzcry8mVVpafD83TnXo", "e868f938ee7aa2a1cce65f6c27aa790a3ea627d85456f211970ff829e9adf4716bb57777526414900a7e55a54e7d14d9059167f15dce4fbc7f516f154b12457f", "bab245acfd5102bb3c171ef943d59f31ebb2fe829f715ddd0ed26b646d06af65aa9209a39c06728ee40b8c5b0043c51b45ede614671632dc3324b534f4284bfb"),
            (11, "020992ec32910a969d966f1b23e8baf95a46401c090b9e0fc9620c880d5482d4c0150b4273613e3108e7abe32d69c18e14ef7df597a862df59e40416d528e1708ea3", "5C9LDY49fGoU4Xt4yhmRDTXB6zTkA6Z1nuZvosKvVbAe2PRo", "92ec32910a969d966f1b23e8baf95a46401c090b9e0fc9620c880d5482d4c0150b4273613e3108e7abe32d69c18e14ef7df597a862df59e40416d528e1708ea3", "92ec32910a969d966f1b23e8baf95a46401c090b9e0fc9620c880d5482d4c0150b4273613e3108e7abe32d69c18e14ef7df597a862df59e40416d528e1708ea3"),
            (12, "02080f3dfeac3d9d5407c85179468c29e7671d0bee665be1580120296bbf4c9fcbc1abb435699aeb8aa4ab3cd2476c6cb7896e70bf6398e5564e3ad6a3caf817676d", "5D5cbJgx5TAzQ9tZDXboUgyNwWSdkxRALHUDzZoR7N5km6Lb", "f6ee7054d6587decf7c67d6f0f019f499d08d036f997067a37fe2e9f49c8f00c6575b5794b3170fc65eb4b6e6d69d1df6200fe55cae4b8cf67d943e650b4830a", "6083636a9ee2f5c0cfacf74d458c443476d74156c25278b953b6939d393aefd9c01f641b1a0f081cb8e4abc01263a8f06fa6e31adb73afd29f980698ebbca833"),
        ] {
            let key = Keypair::from_mnemonic(PHRASE, crypto, None).unwrap();
            let active = key.at_generation(if is_fixed_pq_crypto(crypto) { 0 } else { 7 }).unwrap();
            assert_eq!(hex::encode(key.mldsa_descriptor().unwrap()), descriptor);
            assert_eq!(key.ss58_address(), address);
            assert_eq!(hex::encode(active.mldsa_current_commitment().unwrap()), current);
            assert_eq!(hex::encode(active.mldsa_next_commitment().unwrap()), next);
        }
    }
}
