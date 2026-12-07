use super::*;
use fips204::traits::{KeyGen, Signer as _};
use std::io::Write;
use std::{fs, io, path::Path};

pub struct Signer {
    public_key: Vec<u8>,
    private_key: ml_dsa_65::PrivateKey,
}

impl Signer {
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let (public, private_key) = ml_dsa_65::KG::keygen_from_seed(seed);
        Self {
            public_key: public.into_bytes().to_vec(),
            private_key,
        }
    }
    pub fn public_key(&self) -> &[u8] {
        &self.public_key
    }
    pub fn account(&self) -> Account {
        account_id(&self.public_key)
    }
    pub(crate) fn sign(&self, domain: &[u8], message: &[u8]) -> Vote {
        // FIPS 204's deterministic mode uses the all-zero 32-byte optional
        // randomness field. The signer still requires the private key.
        let sig = self
            .private_key
            .try_sign_with_seed(&[0; 32], message, domain)
            .expect("fixed valid ML-DSA context");
        Vote {
            public_key: self.public_key.clone(),
            signature: sig.to_vec(),
        }
    }
    pub fn sign_scp_externalize(&self, statement: &[u8]) -> Vote {
        self.sign(b"silt-scp-prototype/consensus-envelope/v1", statement)
    }
    pub fn sign_scp_attendance(&self, genesis: &Hash, height: u32, hash: &Hash) -> Vote {
        self.sign(b"silt-scp/parent-attendance/v1", &(genesis, height, hash).encode())
    }
    pub fn sign_scp_manifest(&self, genesis: &Hash, height: u32, hash: &Hash, count: u32, root: &Hash) -> Vote {
        self.sign(b"silt-scp/attendance-manifest/v1", &(genesis, height, hash, count, root).encode())
    }
    pub fn sign_action(&self, genesis: &Hash, payload: &[u8]) -> Vote {
        self.sign(ACTION_DOMAIN, &(genesis, payload).encode())
    }
    /// Record before signing. All processes sharing a key must use this same
    /// durable, pre-existing directory (including after database recovery).
    pub fn sign_vote(&self, directory: &Path, proposal: &Proposal) -> io::Result<Vote> {
        let message = proposal.encode();
        let filename = format!(
            "{}-{}-{}.vote",
            hex(&proposal.genesis),
            hex(&self.account()),
            proposal.height
        );
        let path = directory.join(filename);
        let key = hex(&self.account());
        let guard = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(format!("{key}.vote-lock")))?;
        guard.lock()?;
        // An interrupted write can only leave staging data. Unlink before
        // reopening: after a crash this name may link to a published vote.
        if !path.try_exists()? {
            let staging = directory.join(format!("{key}.vote-pending"));
            match fs::remove_file(&staging) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => (),
            }
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staging)?;
            file.write_all(&message)?;
            file.sync_all()?;
            drop(file);
            // Publish without overwriting a vote, including one made by a
            // process using the historical create-new-only signer.
            match fs::hard_link(&staging, &path) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => (),
            }
            fs::remove_file(staging)?;
        }
        if fs::read(&path)? != message {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "conflicting or incomplete durable vote lock",
            ));
        }
        fs::File::open(&path)?.sync_all()?;
        fs::File::open(directory)?.sync_all()?;
        Ok(self.sign(VOTE_DOMAIN, &message))
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(2 * bytes.len());
    for value in bytes {
        write!(&mut out, "{value:02x}").expect("write to String");
    }
    out
}
