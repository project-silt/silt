//! User-account signatures. Checkpoint votes and session-key rotation continue
//! to use the separate ML-DSA-only verifier in silt-consensus.
use crate::{Account, Action, SignedTx};
use alloc::vec::Vec;
use codec::Encode;
use frame_support::pallet_prelude::*;
use sha2::{Digest, Sha384};
use silt_consensus::Vote;

const SR_ACCOUNT_DOMAIN: &[u8] = b"silt-sr25519-account-v16\0";
const SR_ACTION_DOMAIN: &[u8] = b"silt-sdk/sr25519/account-action/v1";

/// The external sr25519 address encodes the original Bittensor public key.
/// Keep its Silt ledger identity in a separate hash domain from every PQ key:
/// treating arbitrary existing account IDs as curve keys would downgrade them.
pub fn sr25519_account(public: &[u8; 32]) -> Account {
    let digest = Sha384::new()
        .chain_update(SR_ACCOUNT_DOMAIN)
        .chain_update(public)
        .finalize();
    digest[..32].try_into().expect("32 bytes")
}

/// Sign with a Substrate sr25519 pair (Schnorrkel's "substrate" context).
pub fn sr25519_action_payload(genesis: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    (SR_ACTION_DOMAIN, genesis, payload).encode()
}

#[frame_support::storage_alias]
type PublicKeys = StorageMap<SiltAccountAuth, Blake2_128Concat, Account, Account>;

/// Published only after the ledger has authenticated a transaction from this account.
pub fn sr25519_public(account: &Account) -> Option<Account> {
    PublicKeys::get(account)
}

pub(crate) fn remember(account: Account, auth: &Vote) {
    if let Ok(public) = <Account>::try_from(auth.public_key.as_slice()) {
        if !PublicKeys::contains_key(account) {
            PublicKeys::insert(account, public);
        }
    }
}

pub(crate) fn verify(
    genesis: &[u8; 32],
    payload: &[u8],
    auth: &Vote,
) -> Result<Account, &'static str> {
    // Sizes unambiguously distinguish the two credential types in the original
    // Vote wire envelope. Historical transaction bytes and IDs stay identical.
    #[cfg(all(feature = "sdk", not(feature = "quantum-accounts-v32")))]
    if let Ok(public) = <&[u8; 32]>::try_from(auth.public_key.as_slice()) {
        if !crate::sdk::transactions::Enabled::<crate::Runtime>::get() {
            return Err("sr25519 spending requires the SDK chain");
        }
        if *public == [0; 32] {
            return Err("invalid sr25519 identity key");
        }
        let signature: [u8; 64] = auth
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| "wrong sr25519 signature length")?;
        if !sp_io::crypto::sr25519_verify(
            &sp_core::sr25519::Signature::from_raw(signature),
            &sr25519_action_payload(genesis, payload),
            &sp_core::sr25519::Public::from_raw(*public),
        ) {
            return Err("invalid sr25519 account signature");
        }
        return Ok(sr25519_account(public));
    }
    silt_consensus::verify_action(genesis, payload, auth)
}

/// The v32 chain commits weights using the Silt account ID of its ML-DSA signer.
pub(crate) fn matches_weight_hotkey(hotkey: &Account, signer: &Account) -> bool {
    #[cfg(not(feature = "quantum-accounts-v32"))]
    if sr25519_account(hotkey) == *signer {
        return true;
    }
    hotkey == signer
}

pub fn requires_native_account(action: &Action) -> bool {
    #[cfg(feature = "key-migration-wire")]
    if matches!(
        action,
        Action::Paid {
            call: crate::economy::EconomicCall::Stake(
                crate::staking::StakeCall::BondWithSigner { .. }
            ),
            ..
        }
    ) {
        return true;
    }
    matches!(action, Action::Bond { .. })
}

pub(crate) fn authenticate_tx(genesis: &[u8; 32], tx: &SignedTx) -> Result<Account, &'static str> {
    if tx.auth.public_key.len() == 32 && requires_native_account(&tx.action) {
        return Err("chain validator bonds require an ML-DSA account");
    }
    #[cfg(feature = "key-migration-wire")]
    if tx.auth.public_key.len() == 32
        && matches!(
            tx.action,
            Action::Paid {
                call: crate::economy::EconomicCall::Custody(crate::migration::Call::Accept { .. }),
                ..
            }
        )
    {
        return Err("custody handover must be accepted by an ML-DSA account");
    }
    verify(genesis, &(tx.nonce, &tx.action).encode(), &tx.auth)
}
