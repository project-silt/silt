//! Silt v2 seat-key declarations (silt/V2-MIGRATION.md section 8).
//!
//! Before the old chain halts, the owner of each v46 bond declares the ML-DSA-65 seat key its
//! founding seat will use on v2. A declaration is two signatures over one message:
//!
//! - the old account's key (Silt v1 ML-DSA-65; the account ID is
//!   `SHA-384("silt-ml-dsa-65-account-v9\0" || pk)[..32]`) under [`ACCOUNT_CONTEXT`], so only
//!   the bond's owner can name its seat key;
//! - the seat key itself under [`SEAT_POP_CONTEXT`] (proof of possession), so nobody can
//!   declare someone else's seat key.
//!
//! The message binds the old chain's genesis hash, so a declaration is valid for exactly one
//! migration and is never a valid v1 or v2 transaction signature.

use alloc::vec::Vec;
use subtensor_hashed::mldsa::{self, PublicKeyBytes, SignatureBytes};

/// The message domain and the account signature's ML-DSA context.
pub const ACCOUNT_CONTEXT: &[u8] = b"silt-v2/seat-key/v1";
/// The seat key's proof-of-possession ML-DSA context.
pub const SEAT_POP_CONTEXT: &[u8] = b"silt-v2/seat-key-pop/v1";

/// `ACCOUNT_CONTEXT || old_genesis || account || seat_key` (19 + 32 + 32 + 1,952 bytes).
pub fn message(old_genesis: &[u8; 32], account: &[u8; 32], seat_key: &PublicKeyBytes) -> Vec<u8> {
    let mut m = Vec::with_capacity(
        ACCOUNT_CONTEXT
            .len()
            .saturating_add(64)
            .saturating_add(seat_key.len()),
    );
    m.extend_from_slice(ACCOUNT_CONTEXT);
    m.extend_from_slice(old_genesis);
    m.extend_from_slice(account);
    m.extend_from_slice(seat_key);
    m
}

/// A declaration, decoded from its JSON hex fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub old_genesis: [u8; 32],
    pub account: [u8; 32],
    pub account_public_key: PublicKeyBytes,
    pub seat_key: PublicKeyBytes,
    pub account_signature: SignatureBytes,
    pub seat_pop: SignatureBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationError {
    WrongGenesis,
    /// `account` is not the v1 account of `account_public_key`.
    AccountMismatch,
    BadAccountSignature,
    BadSeatPop,
    /// The account key and the seat key are the same key.
    SeatKeyIsAccountKey,
}

impl Declaration {
    /// Every check, in a fixed order; the first failure is returned.
    pub fn verify(&self, expected_old_genesis: &[u8; 32]) -> Result<(), DeclarationError> {
        if &self.old_genesis != expected_old_genesis {
            return Err(DeclarationError::WrongGenesis);
        }
        if mldsa::legacy_account_id(&self.account_public_key) != self.account {
            return Err(DeclarationError::AccountMismatch);
        }
        if self.seat_key == self.account_public_key {
            return Err(DeclarationError::SeatKeyIsAccountKey);
        }
        let m = message(&self.old_genesis, &self.account, &self.seat_key);
        if !mldsa::verify_message(
            &self.account_public_key,
            &m,
            ACCOUNT_CONTEXT,
            &self.account_signature,
        ) {
            return Err(DeclarationError::BadAccountSignature);
        }
        if !mldsa::verify_message(&self.seat_key, &m, SEAT_POP_CONTEXT, &self.seat_pop) {
            return Err(DeclarationError::BadSeatPop);
        }
        Ok(())
    }

    /// Sign both halves (tests and holders of raw seeds; siltcli signs the account half
    /// from an encrypted v1 key file). Deterministic (zero randomness).
    pub fn sign(
        old_genesis: [u8; 32],
        account_seed: &[u8; 32],
        seat_seed: &[u8; 32],
    ) -> Result<Self, &'static str> {
        let account_public_key = mldsa::public_key_from_seed(account_seed)?;
        let seat_key = mldsa::public_key_from_seed(seat_seed)?;
        let account = mldsa::legacy_account_id(&account_public_key);
        let m = message(&old_genesis, &account, &seat_key);
        Ok(Self {
            old_genesis,
            account,
            account_public_key,
            seat_key,
            account_signature: mldsa::sign_message(account_seed, &m, ACCOUNT_CONTEXT, &[0; 32])?,
            seat_pop: sign_pop(seat_seed, &old_genesis, &account)?,
        })
    }
}

/// The account's half, from a raw v1 seed: `(account, account public key, signature)`.
pub fn sign_account(
    account_seed: &[u8; 32],
    old_genesis: &[u8; 32],
    seat_key: &PublicKeyBytes,
) -> Result<([u8; 32], PublicKeyBytes, SignatureBytes), &'static str> {
    let public_key = mldsa::public_key_from_seed(account_seed)?;
    let account = mldsa::legacy_account_id(&public_key);
    let signature = mldsa::sign_message(
        account_seed,
        &message(old_genesis, &account, seat_key),
        ACCOUNT_CONTEXT,
        &[0; 32],
    )?;
    Ok((account, public_key, signature))
}

/// The seat key's half: its signature over the declaration message for `account`.
pub fn sign_pop(
    seat_seed: &[u8; 32],
    old_genesis: &[u8; 32],
    account: &[u8; 32],
) -> Result<SignatureBytes, &'static str> {
    let seat_key = mldsa::public_key_from_seed(seat_seed)?;
    mldsa::sign_message(
        seat_seed,
        &message(old_genesis, account, &seat_key),
        SEAT_POP_CONTEXT,
        &[0; 32],
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    const G: [u8; 32] = [0x3b; 32];

    #[test]
    fn valid_declaration_verifies() {
        let d = Declaration::sign(G, &[1; 32], &[2; 32]).unwrap();
        assert_eq!(d.verify(&G), Ok(()));
        assert_eq!(
            d.account,
            mldsa::legacy_account_id(&mldsa::public_key_from_seed(&[1; 32]).unwrap())
        );
    }

    #[test]
    fn every_field_is_bound() {
        let d = Declaration::sign(G, &[1; 32], &[2; 32]).unwrap();
        assert_eq!(d.verify(&[0; 32]), Err(DeclarationError::WrongGenesis));
        let mut x = d.clone();
        x.old_genesis = [0; 32];
        assert_eq!(
            x.verify(&[0; 32]),
            Err(DeclarationError::BadAccountSignature)
        );
        let mut x = d.clone();
        x.account[0] ^= 1;
        assert_eq!(x.verify(&G), Err(DeclarationError::AccountMismatch));
        // Another seat key: the account did not sign it, and its PoP does not match.
        let mut x = d.clone();
        x.seat_key = mldsa::public_key_from_seed(&[3; 32]).unwrap();
        assert_eq!(x.verify(&G), Err(DeclarationError::BadAccountSignature));
        let mut x = d.clone();
        x.seat_pop = sign_pop(&[3; 32], &G, &d.account).unwrap();
        assert_eq!(x.verify(&G), Err(DeclarationError::BadSeatPop));
        // Someone else's account signing a stolen seat key fails the PoP.
        let thief = Declaration::sign(G, &[4; 32], &[5; 32]).unwrap();
        let mut x = thief.clone();
        x.seat_key = d.seat_key;
        let m = message(&G, &thief.account, &x.seat_key);
        x.account_signature = mldsa::sign_message(&[4; 32], &m, ACCOUNT_CONTEXT, &[0; 32]).unwrap();
        x.seat_pop = d.seat_pop;
        assert_eq!(x.verify(&G), Err(DeclarationError::BadSeatPop));
        // The account key as its own seat key.
        let same = Declaration::sign(G, &[6; 32], &[6; 32]).unwrap();
        assert_eq!(same.verify(&G), Err(DeclarationError::SeatKeyIsAccountKey));
    }

    #[test]
    fn contexts_are_bound() {
        let d = Declaration::sign(G, &[1; 32], &[2; 32]).unwrap();
        let m = message(&G, &d.account, &d.seat_key);
        // Swapping the two signatures' contexts fails.
        let mut x = d.clone();
        x.account_signature =
            mldsa::sign_message(&[1; 32], &m, SEAT_POP_CONTEXT, &[0; 32]).unwrap();
        assert_eq!(x.verify(&G), Err(DeclarationError::BadAccountSignature));
        let mut x = d.clone();
        x.seat_pop = mldsa::sign_message(&[2; 32], &m, ACCOUNT_CONTEXT, &[0; 32]).unwrap();
        assert_eq!(x.verify(&G), Err(DeclarationError::BadSeatPop));
        // A v2 legacy transaction signature context never verifies as a declaration.
        let mut x = d.clone();
        x.account_signature =
            mldsa::sign_message(&[1; 32], &m, mldsa::LEGACY_TRANSACTION_CONTEXT, &[0; 32]).unwrap();
        assert_eq!(x.verify(&G), Err(DeclarationError::BadAccountSignature));
    }
}
