//! Bindings for `bittensor_core::keys` — the portable subset of the Python
//! binding's `Keypair` surface. Host-only pieces (keyfiles, NaCl sealed-box
//! encrypt/decrypt, encrypted-JSON import) are deliberately absent.

use bittensor_core::keys::{self, DEFAULT_SS58_FORMAT};
use wasm_bindgen::prelude::*;

use crate::errors::{to_js_err, value_err};

/// Crypto type codes, matching the py-substrate-interface / btwallet
/// convention (`CRYPTO_ED25519 = 0`, `CRYPTO_SR25519 = 1`).
#[wasm_bindgen]
#[derive(Clone, Copy)]
pub enum CryptoType {
    Ed25519 = 0,
    Sr25519 = 1,
    Hashed = 4,
    HashedEd25519 = 6,
    /// Rotating (registered) ML-DSA-65 account: HashedAccounts profile 4.
    MlDsa65 = 7,
    /// Registration-free fixed ML-DSA-65 account: profile 5.
    MlDsa65Fixed = 8,
    /// Fixed Falcon-512 (profile 7) and rotating Falcon-512 (profile 6).
    Falcon512 = 9,
    Falcon512Hashed = 10,
    /// Fixed Falcon-1024 (profile 9) and rotating Falcon-1024 (profile 8).
    Falcon1024 = 11,
    Falcon1024Hashed = 12,
}

fn crypto_code(crypto_type: Option<CryptoType>) -> u8 {
    match crypto_type.unwrap_or(CryptoType::Sr25519) {
        CryptoType::Ed25519 => keys::CRYPTO_ED25519,
        CryptoType::Sr25519 => keys::CRYPTO_SR25519,
        CryptoType::Hashed => keys::CRYPTO_HASHED,
        CryptoType::HashedEd25519 => keys::CRYPTO_HASHED_ED25519,
        CryptoType::MlDsa65 => keys::CRYPTO_MLDSA65,
        CryptoType::MlDsa65Fixed => keys::CRYPTO_MLDSA65_FIXED,
        CryptoType::Falcon512 => keys::CRYPTO_FALCON512,
        CryptoType::Falcon512Hashed => keys::CRYPTO_FALCON512_HASHED,
        CryptoType::Falcon1024 => keys::CRYPTO_FALCON1024,
        CryptoType::Falcon1024Hashed => keys::CRYPTO_FALCON1024_HASHED,
    }
}

/// Accept the same lenient message inputs the Python binding takes: a
/// Uint8Array, a `0x`-hex string, or a plain UTF-8 string.
fn coerce_message_bytes(message: &JsValue) -> Result<Vec<u8>, JsValue> {
    if let Some(text) = message.as_string() {
        if let Some(hex_part) = text.strip_prefix("0x") {
            return hex::decode(hex_part)
                .map_err(|error| value_err(format!("invalid hex message: {error}")));
        }
        return Ok(text.into_bytes());
    }
    if let Some(bytes) = message.dyn_ref::<js_sys::Uint8Array>() {
        return Ok(bytes.to_vec());
    }
    Err(value_err("message must be a string or Uint8Array"))
}

/// An sr25519 or ed25519 keypair backed by the workspace's sp-core.
#[wasm_bindgen]
pub struct Keypair {
    inner: keys::Keypair,
}

#[wasm_bindgen]
impl Keypair {
    /// Public-only keypair from an SS58 address and/or raw public key bytes.
    #[wasm_bindgen(constructor)]
    pub fn new(
        ss58_address: Option<String>,
        public_key: Option<Vec<u8>>,
        crypto_type: Option<CryptoType>,
        ss58_format: Option<u16>,
    ) -> Result<Keypair, JsValue> {
        let inner = keys::Keypair::new(
            ss58_address.as_deref(),
            public_key.as_deref(),
            crypto_code(crypto_type),
            ss58_format.unwrap_or(DEFAULT_SS58_FORMAT),
        )
        .map_err(to_js_err)?;
        Ok(Self { inner })
    }

    /// Derive a keypair from a BIP39 mnemonic (with optional password).
    #[wasm_bindgen(js_name = fromMnemonic)]
    pub fn from_mnemonic(
        mnemonic: &str,
        crypto_type: Option<CryptoType>,
        password: Option<String>,
        account_type: Option<String>,
    ) -> Result<Keypair, JsValue> {
        let inner = keys::Keypair::from_mnemonic(
            mnemonic,
            keys::account_crypto_type(crypto_code(crypto_type), account_type.as_deref())
                .map_err(to_js_err)?,
            password.as_deref(),
        )
        .map_err(to_js_err)?;
        Ok(Self { inner })
    }

    #[wasm_bindgen(getter, js_name = accountType)]
    pub fn account_type(&self) -> String {
        self.inner.account_type().into()
    }

    #[wasm_bindgen(getter, js_name = signingScheme)]
    pub fn signing_scheme(&self) -> String {
        self.inner.signing_scheme().into()
    }

    /// Derive a keypair from a 32-byte seed.
    #[wasm_bindgen(js_name = fromSeed)]
    pub fn from_seed(
        seed: &[u8],
        crypto_type: Option<CryptoType>,
        account_type: Option<String>,
    ) -> Result<Keypair, JsValue> {
        let inner = keys::Keypair::from_seed(
            seed,
            keys::account_crypto_type(crypto_code(crypto_type), account_type.as_deref())
                .map_err(to_js_err)?,
        )
        .map_err(to_js_err)?;
        Ok(Self { inner })
    }

    /// Derive a keypair from a secret URI (e.g. `//Alice` or
    /// `<mnemonic>//hard/soft`).
    #[wasm_bindgen(js_name = fromUri)]
    pub fn from_uri(uri: &str, crypto_type: Option<CryptoType>) -> Result<Keypair, JsValue> {
        let inner = keys::Keypair::from_uri(uri, crypto_code(crypto_type)).map_err(to_js_err)?;
        Ok(Self { inner })
    }

    /// Derive a keypair from a hex-encoded private key or seed bytes.
    #[wasm_bindgen(js_name = fromPrivateKey)]
    pub fn from_private_key(
        private_key: &str,
        crypto_type: Option<CryptoType>,
        account_type: Option<String>,
    ) -> Result<Keypair, JsValue> {
        let inner = keys::Keypair::from_private_key(
            private_key,
            keys::account_crypto_type(crypto_code(crypto_type), account_type.as_deref())
                .map_err(to_js_err)?,
        )
        .map_err(to_js_err)?;
        Ok(Self { inner })
    }

    /// Restore a watch-only rotating account, including its stable identity.
    #[wasm_bindgen(js_name = fromHashedDescriptor)]
    pub fn from_hashed_descriptor(
        descriptor: &[u8],
        ss58_format: Option<u16>,
    ) -> Result<Keypair, JsValue> {
        Ok(Self {
            inner: keys::Keypair::from_hashed_descriptor(
                descriptor,
                ss58_format.unwrap_or(DEFAULT_SS58_FORMAT),
            )
            .map_err(to_js_err)?,
        })
    }

    /// Select the generation read from chain without mutating the wallet.
    #[wasm_bindgen(js_name = atGeneration)]
    pub fn at_generation(&self, generation: u64) -> Result<Keypair, JsValue> {
        Ok(Self {
            inner: self.inner.at_generation(generation).map_err(to_js_err)?,
        })
    }

    #[wasm_bindgen(getter, js_name = hashedDescriptor)]
    pub fn hashed_descriptor(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.authorization_descriptor().map_err(to_js_err)
    }

    /// Signing generation this view is pinned to (see `atGeneration`).
    #[wasm_bindgen(getter, js_name = hashedGeneration)]
    pub fn hashed_generation(&self) -> Result<u64, JsValue> {
        self.inner.authorization_generation().map_err(to_js_err)
    }

    /// Current-generation signing public key (1952 bytes for ML-DSA-65).
    #[wasm_bindgen(getter, js_name = hashedSigningPublicKey)]
    pub fn hashed_signing_public_key(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.authorization_public_key().map_err(to_js_err)
    }

    #[wasm_bindgen(getter, js_name = hashedNextCommitment)]
    pub fn hashed_next_commitment(&self) -> Result<Vec<u8>, JsValue> {
        self.inner
            .authorization_next_commitment()
            .map_err(to_js_err)
    }

    #[wasm_bindgen(js_name = hashedCommitment)]
    pub fn hashed_commitment(&self, generation: u64) -> Result<Vec<u8>, JsValue> {
        self.inner
            .authorization_commitment(generation)
            .map_err(to_js_err)
    }

    /// Sign a complete, unshortened ML-DSA payload; returns the canonical
    /// MlDsaSignerAddress envelope.
    #[wasm_bindgen(js_name = signMldsa)]
    pub fn sign_mldsa(&self, payload: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.inner.sign_mldsa(payload).map_err(to_js_err)
    }

    /// Off-chain post-quantum proof (fixed ML-DSA-65 or Falcon) of `message` in `domain`
    /// ("silt/msg/v1" or "silt/http/v1"): `1 ‖ profile ‖ public key ‖ signature`
    /// (docs/design/pq-offchain-signatures.md).
    #[wasm_bindgen(js_name = signOffchain)]
    pub fn sign_offchain(&self, domain: &[u8], message: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.inner.sign_offchain(domain, message).map_err(to_js_err)
    }

    #[wasm_bindgen(getter, js_name = hashedCurrentCommitment)]
    pub fn hashed_current_commitment(&self) -> Result<Vec<u8>, JsValue> {
        self.inner
            .authorization_current_commitment()
            .map_err(to_js_err)
    }

    #[wasm_bindgen(js_name = hashedReceivingAddress)]
    pub fn hashed_receiving_address(&self) -> Result<String, JsValue> {
        self.inner.hashed_receiving_address().map_err(to_js_err)
    }

    /// Sign a fully composed standard v4 payload for a rotating account.
    #[wasm_bindgen(js_name = signHashed)]
    pub fn sign_hashed(&self, implication: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.inner
            .sign_authorization(implication)
            .map_err(to_js_err)
    }

    /// Generate a fresh mnemonic with `nWords` (12/15/18/21/24; default 12).
    #[wasm_bindgen(js_name = generateMnemonic)]
    pub fn generate_mnemonic(n_words: Option<u32>) -> Result<String, JsValue> {
        keys::Keypair::generate_mnemonic(n_words.unwrap_or(12) as usize).map_err(to_js_err)
    }

    #[wasm_bindgen(getter, js_name = cryptoType)]
    pub fn crypto_type(&self) -> u8 {
        self.inner.crypto_type()
    }

    #[wasm_bindgen(getter, js_name = publicKey)]
    pub fn public_key(&self) -> Vec<u8> {
        self.inner.public_key_bytes().to_vec()
    }

    #[wasm_bindgen(getter, js_name = ss58Address)]
    pub fn ss58_address(&self) -> String {
        self.inner.ss58_address()
    }

    #[wasm_bindgen(getter, js_name = ss58Format)]
    pub fn ss58_format(&self) -> u16 {
        self.inner.ss58_format()
    }

    /// Sign a message (Uint8Array, `0x`-hex string, or UTF-8 string);
    /// returns the raw 64-byte signature.
    pub fn sign(&self, message: &JsValue) -> Result<Vec<u8>, JsValue> {
        let message = coerce_message_bytes(message)?;
        self.inner.sign(&message).map_err(to_js_err)
    }

    /// Verify a signature. Matches btwallet's `<Bytes>` wrapping fallback.
    pub fn verify(&self, message: &JsValue, signature: &[u8]) -> Result<bool, JsValue> {
        let message = coerce_message_bytes(message)?;
        self.inner.verify(&message, signature).map_err(to_js_err)
    }
}

/// Verify a signature against an SS58 address without holding the secret key.
#[wasm_bindgen(js_name = verifySignature)]
pub fn verify_signature(
    message: &JsValue,
    signature: &[u8],
    ss58_address: &str,
    crypto_type: Option<CryptoType>,
) -> Result<bool, JsValue> {
    let message = coerce_message_bytes(message)?;
    keys::verify(&message, signature, ss58_address, crypto_code(crypto_type)).map_err(to_js_err)
}

/// Decode an SS58 address to its raw 32-byte public key.
#[wasm_bindgen(js_name = ss58Decode)]
pub fn ss58_decode(ss58_address: &str) -> Result<Vec<u8>, JsValue> {
    keys::public_key_from_ss58(ss58_address)
        .map(|pk| pk.to_vec())
        .map_err(to_js_err)
}

/// Encode a raw 32-byte public key as an SS58 address.
#[wasm_bindgen(js_name = ss58Encode)]
pub fn ss58_encode(public_key: &[u8], ss58_format: Option<u16>) -> Result<String, JsValue> {
    let public_key = <[u8; 32]>::try_from(public_key)
        .map_err(|_| value_err("public key must be exactly 32 bytes"))?;
    Ok(keys::ss58_from_public(
        public_key,
        ss58_format.unwrap_or(DEFAULT_SS58_FORMAT),
    ))
}

/// Verify an ML-DSA/Falcon authorization envelope against independently
/// resolved authority (descriptor, generation and 64-byte commitment).
#[wasm_bindgen(js_name = verifyMldsaAuthorization)]
pub fn verify_mldsa_authorization(
    proof: &[u8],
    payload: &[u8],
    descriptor: &[u8],
    generation: u64,
    expected_commitment: &[u8],
) -> Result<bool, JsValue> {
    let commitment = <[u8; 64]>::try_from(expected_commitment)
        .map_err(|_| value_err("post-quantum commitment must be 64 bytes"))?;
    keys::verify_mldsa_authorization(proof, payload, descriptor, generation, &commitment)
        .map_err(to_js_err)
}

/// Decode a hashed/ML-DSA receiving address back to its public descriptor.
#[wasm_bindgen(js_name = decodeHashedReceivingAddress)]
pub fn decode_hashed_receiving_address(address: &str) -> Result<Vec<u8>, JsValue> {
    keys::decode_hashed_receiving_address(address).map_err(to_js_err)
}

/// Decode a Silt receiving address (`silt_…`: 61 characters for a classical hashed account,
/// 104 for ML-DSA-65 or Falcon) into its account descriptor, checking prefix, length, encoding
/// and checksum. Other prefixes (`tao_`, `bth1_`, `bth2_`) are refused. Pass the result to
/// `Keypair.fromHashedDescriptor` for the account's SS58 address. Added for Silt Wallet (D3).
#[wasm_bindgen(js_name = decodeReceivingAddress)]
pub fn decode_receiving_address(address: &str) -> Result<Vec<u8>, JsValue> {
    keys::decode_hashed_receiving_address(address).map_err(to_js_err)
}

/// Convert a `silt_` address to the `5…` (SS58, prefix 42) address of the same account.
/// Payments go to that account. v1 accounts have no `silt_` form.
#[wasm_bindgen(js_name = siltAddressToSs58)]
pub fn silt_address_to_ss58(address: &str) -> Result<String, JsValue> {
    keys::silt_address_to_ss58(address).map_err(to_js_err)
}

/// Verify an off-chain post-quantum proof: did `ss58` sign `message` in `domain`?
#[wasm_bindgen(js_name = verifyOffchain)]
pub fn verify_offchain(domain: &[u8], ss58: &str, message: &[u8], proof: &[u8]) -> bool {
    keys::verify_offchain(domain, ss58, message, proof)
}
