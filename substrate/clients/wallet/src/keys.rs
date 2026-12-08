//! Local spending keys. Existing 32-byte ML-DSA seeds retain their original format.
use super::{identity, Account, Result, Signer};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::Value;
use silt_consensus::Vote;
use silt_runtime::account_auth::sr25519_account;
#[cfg(feature = "historical-sr25519")]
use silt_runtime::account_auth::sr25519_action_payload;
#[cfg(feature = "historical-sr25519")]
use sp_core::{sr25519, Pair};
use std::{
    fs,
    io::{Read, Write},
    num::NonZeroU32,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"SILTSR16";
const ML_MAGIC: &[u8; 8] = b"SILTML31";
const PUBLIC_END: usize = MAGIC.len() + 32;
const SALT_END: usize = PUBLIC_END + 16;
const NONCE_END: usize = SALT_END + 12;
const FILE_LEN: usize = NONCE_END + 64 + 16;
const ML_FILE_LEN: usize = NONCE_END + 32 + 16;

pub fn sr_identity(public: &[u8; 32]) -> Value {
    let mut id = identity(sr25519_account(public));
    id["public_key"] = hex::encode(public).into();
    id["bittensor_address"] = identity(*public)["address"].take();
    id["scheme"] = "sr25519".into();
    id
}

pub fn write_key(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn read_key(path: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut data = Zeroizing::new(Vec::with_capacity(FILE_LEN + 1));
    fs::File::open(path)?
        .take((FILE_LEN + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() != 32
        && !(data.len() == FILE_LEN && data.starts_with(MAGIC))
        && !(data.len() == ML_FILE_LEN && data.starts_with(ML_MAGIC))
    {
        return Err("unrecognized wallet key file".into());
    }
    Ok(data)
}

fn cipher(password: &str, salt: &[u8]) -> Result<aead::LessSafeKey> {
    let mut secret = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        secret.as_mut(),
    );
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, secret.as_ref())
            .map_err(|_| "could not initialize wallet encryption")?,
    ))
}

#[cfg(feature = "historical-sr25519")]
pub fn import_sr(uri: &str, password: &str, path: &Path) -> Result<Value> {
    // sp_core treats an omitted phrase as the publicly known development seed.
    let uri = uri.trim();
    if uri.is_empty() || uri.starts_with('/') || uri.contains(['\n', '\r']) {
        return Err(
            "enter your full mnemonic or seed followed by its optional derivation path".into(),
        );
    }
    if password.is_empty() {
        return Err("a wallet encryption password is required".into());
    }
    let pair = sr25519::Pair::from_string(uri, None)
        .map_err(|_| "invalid sr25519 mnemonic, seed or derivation")?;
    seal(
        path,
        MAGIC,
        &pair.public().0,
        Zeroizing::new(pair.to_raw_vec()),
        password,
    )?;
    Ok(sr_identity(&pair.public().0))
}

fn seal(
    path: &Path,
    magic: &[u8; 8],
    id: &Account,
    mut secret: Zeroizing<Vec<u8>>,
    password: &str,
) -> Result<()> {
    if password.is_empty() {
        return Err("a wallet encryption password is required".into());
    }
    let mut data = vec![0; NONCE_END];
    data[..MAGIC.len()].copy_from_slice(magic);
    data[MAGIC.len()..PUBLIC_END].copy_from_slice(id);
    SystemRandom::new()
        .fill(&mut data[PUBLIC_END..])
        .map_err(|_| "secure randomness unavailable")?;
    let key = cipher(password, &data[PUBLIC_END..SALT_END])?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&data[SALT_END..NONCE_END])
        .map_err(|_| "invalid wallet nonce")?;
    let tag = key
        .seal_in_place_separate_tag(
            nonce,
            aead::Aad::from(&data[..PUBLIC_END]),
            secret.as_mut_slice(),
        )
        .map_err(|_| "wallet encryption failed")?;
    data.extend_from_slice(&secret);
    data.extend_from_slice(tag.as_ref());
    write_key(path, &data)
}

pub fn create_encrypted(path: &Path, password: &str) -> Result<Value> {
    let mut seed = Zeroizing::new(vec![0; 32]);
    SystemRandom::new()
        .fill(&mut seed)
        .map_err(|_| "secure randomness unavailable")?;
    let signer = Signer::from_seed(seed.as_slice().try_into()?);
    seal(path, ML_MAGIC, &signer.account(), seed, password)?;
    Ok(public_identity(&signer))
}

fn public_identity(signer: &Signer) -> Value {
    let mut result = identity(signer.account());
    result["public_key"] = hex::encode(signer.public_key()).into();
    result
}

pub fn export_public(path: &str, password: &str) -> Result<Value> {
    with_work_seed(path, password, |seed| {
        let signer = Signer::from_seed(seed);
        Ok((signer.account(), public_identity(&signer)))
    })
}

/// Rewrap a historical bearer seed without overwriting the source or an existing destination.
pub fn protect_raw(source: &str, destination: &Path, password: &str) -> Result<Value> {
    let raw = read_key(source)?;
    if raw.len() != 32 {
        return Err("source must be a historical raw ML-DSA-65 seed".into());
    }
    let account = Signer::from_seed(raw.as_slice().try_into()?).account();
    seal(destination, ML_MAGIC, &account, raw, password)?;
    verify_backup(
        destination.to_str().ok_or("invalid backup filename")?,
        password,
    )
}

/// Confirm both decryption and ownership locally. No signature leaves the process.
pub fn verify_backup(path: &str, password: &str) -> Result<Value> {
    let mut file = read_key(path)?;
    if file.len() != ML_FILE_LEN || !file.starts_with(ML_MAGIC) {
        return Err("verify-backup requires an encrypted native wallet file".into());
    }
    let (account, _) = sign_ml_data(
        &mut file,
        password,
        &[0; 32],
        b"silt/offline-wallet-backup-check/v1",
    )?;
    Ok(identity(account))
}

pub fn inspect(path: &str) -> Result<Value> {
    let data = read_key(path)?;
    if data.len() == 32 {
        return Ok(identity(
            Signer::from_seed(data.as_slice().try_into()?).account(),
        ));
    }
    let id: &Account = data[MAGIC.len()..PUBLIC_END].try_into()?;
    if data.starts_with(ML_MAGIC) {
        Ok(identity(*id))
    } else {
        Ok(sr_identity(id))
    }
}

/// Produce an ML-DSA account proof (session key authorization or release approval).
pub fn sign_ml(
    path: &str,
    password: &str,
    genesis: &[u8; 32],
    payload: &[u8],
) -> Result<(Account, Vote)> {
    let mut file = read_key(path)?;
    sign_ml_data(&mut file, password, genesis, payload)
}

fn sign_ml_data(
    file: &mut [u8],
    password: &str,
    genesis: &[u8; 32],
    payload: &[u8],
) -> Result<(Account, Vote)> {
    checked_ml_seed(file, password, |seed| {
        let signer = Signer::from_seed(seed);
        Ok((signer.account(), (signer.account(), signer.sign_action(genesis, payload))))
    })
}

pub fn with_work_seed<T>(
    path: &str,
    password: &str,
    sign: impl FnOnce(&[u8; 32]) -> Result<(Account, T)>,
) -> Result<T> {
    checked_ml_seed(&mut read_key(path)?, password, sign)
}

fn checked_ml_seed<T>(
    file: &mut [u8],
    password: &str,
    sign: impl FnOnce(&[u8; 32]) -> Result<(Account, T)>,
) -> Result<T> {
    let (seed, expected) = if file.len() == 32 {
        (&*file, None)
    } else if file.starts_with(ML_MAGIC) {
        let expected: Account = file[ML_MAGIC.len()..PUBLIC_END].try_into()?;
        (&*unlock(file, password)?, Some(expected))
    } else {
        return Err("an ML-DSA key is required".into());
    };
    let (author, value) = sign(seed.try_into()?)?;
    if expected.is_some_and(|id| id != author) {
        return Err("encrypted wallet identity mismatch".into());
    }
    Ok(value)
}

fn unlock<'a>(file: &'a mut [u8], password: &str) -> Result<&'a mut [u8]> {
    if password.is_empty() {
        return Err("enter the wallet encryption password".into());
    }
    let (header, sealed) = file.split_at_mut(NONCE_END);
    let key = cipher(password, &header[PUBLIC_END..SALT_END])?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[SALT_END..NONCE_END])
        .map_err(|_| "invalid wallet nonce")?;
    key.open_in_place(nonce, aead::Aad::from(&header[..PUBLIC_END]), sealed)
        .map_err(|_| "incorrect wallet password or damaged key file".into())
}

#[cfg(not(feature = "historical-sr25519"))]
pub use sign_ml as sign;

#[cfg(feature = "historical-sr25519")]
pub fn sign(
    path: &str,
    password: &str,
    genesis: &[u8; 32],
    payload: &[u8],
) -> Result<(Account, Vote)> {
    let mut data = read_key(path)?;
    if data.len() == 32 || data.starts_with(ML_MAGIC) {
        return sign_ml_data(&mut data, password, genesis, payload);
    }
    let expected: [u8; 32] = data[MAGIC.len()..PUBLIC_END].try_into()?;
    let clear = unlock(&mut data, password)?;
    let pair =
        sr25519::Pair::from_seed_slice(clear).map_err(|_| "invalid encrypted signing key")?;
    let public = pair.public().0;
    if public != expected {
        return Err("wallet public key does not match the encrypted signing key".into());
    }
    let signature = pair.sign(&sr25519_action_payload(genesis, payload));
    Ok((
        sr25519_account(&public),
        Vote {
            public_key: public.to_vec(),
            signature: signature.0.to_vec(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "historical-sr25519")]
    use sp_core::crypto::DEV_PHRASE;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn encrypted_native_key_authenticates_identity_and_keeps_existing_files() {
        let mut salt = [0; 16];
        SystemRandom::new().fill(&mut salt).unwrap();
        let path = std::env::temp_dir().join(format!("silt-ml-wallet-{}", hex::encode(salt)));
        let name = path.to_str().unwrap();
        assert!(create_encrypted(&path, "").is_err());
        assert!(!path.exists());
        let id = create_encrypted(&path, "fixture password").unwrap();
        let data = fs::read(&path).unwrap();
        assert_eq!(data.len(), NONCE_END + 32 + 16);
        assert!(data.starts_with(ML_MAGIC));
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(inspect(name).unwrap(), id);
        assert!(create_encrypted(&path, "new password").is_err());
        assert_eq!(fs::read(&path).unwrap(), data);
        assert!(sign(name, "", &[1; 32], b"transfer").is_err());
        assert!(sign(name, "incorrect", &[1; 32], b"transfer").is_err());
        let (account, proof) = sign(name, "fixture password", &[1; 32], b"transfer").unwrap();
        assert_eq!(id["account"], hex::encode(account));
        assert_eq!(
            silt_consensus::verify_action(&[1; 32], b"transfer", &proof).unwrap(),
            account
        );
        for index in [MAGIC.len(), NONCE_END, data.len() - 1] {
            let mut bad = data.clone();
            bad[index] ^= 1;
            fs::write(&path, bad).unwrap();
            assert!(sign(name, "fixture password", &[1; 32], b"transfer").is_err());
        }
        let legacy = path.with_extension("raw");
        write_key(&legacy, &[11; 32]).unwrap();
        let copied = path.with_extension("backup");
        let original = inspect(legacy.to_str().unwrap()).unwrap();
        assert!(verify_backup(legacy.to_str().unwrap(), "unused").is_err());
        let mut raw_prefix = [11; 32];
        raw_prefix[..ML_MAGIC.len()].copy_from_slice(ML_MAGIC);
        let prefix_path = path.with_extension("raw-prefix");
        write_key(&prefix_path, &raw_prefix).unwrap();
        assert!(verify_backup(prefix_path.to_str().unwrap(), "unused").is_err());
        fs::remove_file(prefix_path).unwrap();
        assert_eq!(
            protect_raw(legacy.to_str().unwrap(), &copied, "recovery").unwrap(),
            original
        );
        assert!(protect_raw(legacy.to_str().unwrap(), &copied, "other").is_err());
        assert!(verify_backup(copied.to_str().unwrap(), "other").is_err());
        assert_eq!(fs::read(&legacy).unwrap(), [11; 32]);
        fs::remove_file(legacy).unwrap();
        fs::remove_file(copied).unwrap();
        fs::remove_file(path).unwrap();
    }

    #[cfg(not(feature = "historical-sr25519"))]
    #[test]
    fn may_inspect_an_archived_public_identity_but_cannot_sign_with_it() {
        let mut id = [0; 16];
        SystemRandom::new().fill(&mut id).unwrap();
        let path = std::env::temp_dir().join(format!("silt-readonly-{}", hex::encode(id)));
        let mut file = [0; FILE_LEN];
        file[..MAGIC.len()].copy_from_slice(MAGIC);
        file[MAGIC.len()..PUBLIC_END].fill(19);
        write_key(&path, &file).unwrap();
        let name = path.to_str().unwrap();
        assert_eq!(inspect(name).unwrap(), sr_identity(&[19; 32]));
        assert_eq!(sign(name, "unused", &[1; 32], b"pay").unwrap_err().to_string(), "an ML-DSA key is required");
        fs::remove_file(path).unwrap();
    }

    #[cfg(feature = "historical-sr25519")]
    #[test]
    fn imports_standard_alice_and_protects_her_key_and_identity() {
        let mut random = [0u8; 16];
        SystemRandom::new().fill(&mut random).unwrap();
        let path = std::env::temp_dir().join(format!("silt-wallet-test-{}", hex::encode(random)));
        let filename = path.to_str().unwrap();
        assert!(import_sr("//Alice", "pass", &path).is_err());
        assert!(!path.exists());
        let uri = format!("{DEV_PHRASE}//Alice");
        let id = import_sr(&uri, "wallet test password", &path).unwrap();
        assert_eq!(
            id["public_key"],
            "d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d"
        );
        assert_eq!(
            id["bittensor_address"],
            sp_core::sr25519::Pair::from_string("//Alice", None)
                .unwrap()
                .public()
                .to_string()
        );
        assert_ne!(id["bittensor_address"], id["address"]);
        assert_eq!(inspect(filename).unwrap(), id);
        let data = fs::read(&path).unwrap();
        assert_eq!(data.len(), FILE_LEN);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!data
            .windows(DEV_PHRASE.len())
            .any(|b| b == DEV_PHRASE.as_bytes()));
        assert!(import_sr(&uri, "different", &path).is_err());
        assert!(sign(filename, "wrong password", &[2; 32], b"example").is_err());
        let (account, vote) = sign(filename, "wallet test password", &[2; 32], b"example").unwrap();
        assert_eq!(hex::encode(account), id["account"].as_str().unwrap());
        let public = sr25519::Public::from_raw(vote.public_key.try_into().unwrap());
        let signature = sr25519::Signature::from_raw(vote.signature.try_into().unwrap());
        assert!(sr25519::Pair::verify(
            &signature,
            sr25519_action_payload(&[2; 32], b"example"),
            &public
        ));
        assert!(!sr25519::Pair::verify(
            &signature,
            sr25519_action_payload(&[3; 32], b"example"),
            &public
        ));
        let mut corrupt = data.clone();
        corrupt[MAGIC.len()] ^= 1;
        fs::write(&path, corrupt).unwrap();
        assert!(sign(filename, "wallet test password", &[2; 32], b"example").is_err());
        fs::remove_file(path).unwrap();
    }
}
