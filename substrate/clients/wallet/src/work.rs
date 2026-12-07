//! Offline work proofs use an ML-DSA context separate from every chain signature.
use super::{hash, keys, Result};
use codec::Encode;
use fips204::{
    ml_dsa_65,
    traits::{KeyGen, SerDes, Signer, Verifier},
};
use serde::Deserialize;
use serde_json::{json, Value};
use silt_consensus::{account_id, Account};

const CONTEXT: &[u8] = b"silt/subnet-work/v1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    genesis: String,
    netuid: u64,
    validator: String,
    miner: String,
    challenge: String,
    expires: u64,
    job_sha256: String,
    result_sha256: Option<String>,
}

impl Message {
    fn transcript(&self) -> Result<(Account, Vec<u8>)> {
        if self.netuid == 0 || self.expires == 0 {
            return Err("work requires a registered subnet and an expiry".into());
        }
        let miner = hash(&self.miner)?;
        let validator = hash(&self.validator)?;
        let result = self.result_sha256.as_deref().map(hash).transpose()?;
        let author = if result.is_some() { miner } else { validator };
        Ok((
            author,
            (
                hash(&self.genesis)?,
                self.netuid,
                validator,
                miner,
                hash(&self.challenge)?,
                self.expires,
                hash(&self.job_sha256)?,
                result,
            )
                .encode(),
        ))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignRequest {
    message: Message,
    #[serde(default)]
    wallet_password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyRequest {
    message: Message,
    proof: Proof,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    public_key: String,
    signature: String,
}

pub fn sign(path: &str, req: SignRequest) -> Result<Value> {
    let (expected, transcript) = req.message.transcript()?;
    let password = zeroize::Zeroizing::new(req.wallet_password);
    keys::with_work_seed(path, &password, |seed| {
        let (public, secret) = ml_dsa_65::KG::keygen_from_seed(seed);
        let pk = public.into_bytes();
        let author = account_id(&pk);
        if author != expected {
            return Err("work proof requires the enrolled key for this role".into());
        }
        let sig = secret.try_sign_with_seed(&[0; 32], &transcript, CONTEXT)?;
        Ok((
            author,
            json!({"public_key": hex::encode(pk), "signature": hex::encode(sig)}),
        ))
    })
}

pub fn verify(req: VerifyRequest) -> Result<Value> {
    let (author, transcript) = req.message.transcript()?;
    let pk = hex::decode(req.proof.public_key)?;
    let sig = hex::decode(req.proof.signature)?;
    let public = ml_dsa_65::PublicKey::try_from_bytes(
        pk.as_slice()
            .try_into()
            .map_err(|_| "wrong work public key length")?,
    )?;
    if account_id(&pk) != author
        || !public.verify(
            &transcript,
            sig.as_slice()
                .try_into()
                .map_err(|_| "wrong work signature length")?,
            CONTEXT,
        )
    {
        return Err("invalid work proof for this role and job".into());
    }
    Ok(json!({"account":hex::encode(author)}))
}
