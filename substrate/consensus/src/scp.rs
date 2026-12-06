//! Verifies the fixed, operator-pinned quorums of the private PoW-to-SCP experiment.
use base64::{engine::general_purpose::STANDARD, Engine};
use fips204::{
    ml_dsa_65,
    traits::{SerDes, Verifier},
};
use serde::{
    de::{MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

pub const TERMINAL_HEIGHT: u32 = 400_000;
pub const ENGINE: [u8; 4] = *b"SSCP";
const NETWORK: &str = "silt-scp-private-handoff-v1";
const CONTEXT: &[u8] = b"silt-scp-prototype/consensus-envelope/v1";
const MAX_BYTES: usize = 1_048_576;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrustFile {
    genesis: String,
    terminal: String,
    threshold: u16,
    #[serde(rename = "publicKeys", deserialize_with = "read_keys")]
    public_keys: BTreeMap<String, String>,
    #[serde(default)]
    successor: Option<SuccessorFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SuccessorFile {
    start_height: u32,
    #[serde(default)]
    successor: Option<Box<SuccessorFile>>,
    threshold: u16,
    #[serde(deserialize_with = "read_keys")]
    public_keys: BTreeMap<String, String>,
}

fn read_keys<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Keys;
    impl<'de> Visitor<'de> for Keys {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("distinct validator names")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Self::Value, A::Error> {
            let mut keys = BTreeMap::new();
            while let Some((id, pk)) = a.next_entry::<String, String>()? {
                if keys.insert(id, pk).is_some() {
                    return Err(serde::de::Error::custom("duplicate validator name"));
                }
            }
            Ok(keys)
        }
    }
    deserializer.deserialize_map(Keys)
}

pub struct Anchor {
    genesis: [u8; 32],
    terminal: [u8; 32],
    threshold: u16,
    public_keys: BTreeMap<String, ml_dsa_65::PublicKey>,
    session: [u8; 32],
    commitment: [u8; 32],
    successor: Option<(u32, Box<Anchor>)>,
}

fn digest_hex(value: &str) -> Result<[u8; 32], String> {
    let mut digest = [0; 32];
    hex::decode_to_slice(value, &mut digest).map_err(|_| "invalid block hash")?;
    if hex::encode(digest) != value {
        return Err("expected lowercase block hash".into());
    }
    Ok(digest)
}

impl Anchor {
    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("oversized SCP trust file".into());
        }
        let trust: TrustFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut root = Self::for_roster(&trust.genesis, &trust.terminal, trust.threshold, trust.public_keys)?;
        let mut entries = Vec::new();
        let mut cursor = trust.successor.map(Box::new);
        let mut previous = TERMINAL_HEIGHT + 1;
        while let Some(next) = cursor {
            if next.start_height <= previous || entries.len() >= 16 {
                return Err("invalid or oversized quorum rotation schedule".into());
            }
            previous = next.start_height;
            entries.push((previous, Self::for_roster(&trust.genesis, &trust.terminal, next.threshold, next.public_keys)?));
            cursor = next.successor;
        }
        if entries.is_empty() { return Ok(root); }
        let mut child = None;
        for (height, mut roster) in entries.into_iter().rev() {
            roster.attach(child);
            child = Some((height, Box::new(roster)));
        }
        root.attach(child);
        let mut session = Sha256::new();
        session.update(b"silt-scp/private-handoff-scheduled/v1\0");
        session.update(root.genesis);
        session.update(root.terminal);
        session.update(root.commitment);
        let shared: [u8;32] = session.finalize().into();
        let mut current = &mut root;
        loop {
            current.session = shared;
            match current.successor.as_mut() {
                Some((_, next)) => current = next,
                None => break,
            }
        }
        Ok(root)
    }

    fn attach(&mut self, successor: Option<(u32, Box<Anchor>)>) {
        if let Some((height, next)) = &successor {
            let mut commitment = Sha256::new();
            commitment.update(b"silt-scp/schedule/v1\0");
            commitment.update(self.commitment);
            commitment.update(height.to_be_bytes());
            commitment.update(next.commitment);
            self.commitment = commitment.finalize().into();
        }
        self.successor = successor;
    }

    pub fn rotations(&self) -> impl Iterator<Item=u32> + '_ {
        std::iter::successors(self.successor.as_ref(), |(_, next)| next.successor.as_ref())
            .map(|(height,_)| *height)
    }

    fn for_roster(
        genesis: &str,
        terminal: &str,
        threshold: u16,
        keys: BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let genesis = digest_hex(genesis)?;
        let terminal = digest_hex(terminal)?;
        let count = keys.len();
        let required = usize::from(threshold);
        if count == 0 || count > crate::MAX_VALIDATORS || required <= count / 2 || required > count
        {
            return Err("fixed SCP quorum must intersect and be satisfiable".into());
        }
        let mut hash = Sha256::new();
        hash.update(b"silt-scp/private-handoff/v1\0");
        hash.update(genesis);
        hash.update(terminal);
        let mut roster = Sha256::new();
        roster.update(b"silt-scp/roster/v1\0");
        roster.update(threshold.to_be_bytes());
        roster.update((count as u16).to_be_bytes());
        hash.update(threshold.to_be_bytes());
        hash.update((count as u16).to_be_bytes());
        let mut public_keys = BTreeMap::new();
        let mut distinct = BTreeSet::new();
        for (id, pk) in keys {
            if id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            {
                return Err("invalid private SCP validator name".into());
            }
            let raw: [u8; 1952] = STANDARD
                .decode(&pk)
                .map_err(|_| "invalid validator key encoding")?
                .try_into()
                .map_err(|_| "expected ML-DSA-65 public key")?;
            if !distinct.insert(raw) {
                return Err("shared SCP validator key".into());
            }
            let public = ml_dsa_65::PublicKey::try_from_bytes(raw)
                .map_err(|_| "invalid ML-DSA-65 public key")?;
            roster.update((id.len() as u16).to_be_bytes());
            roster.update(id.as_bytes());
            roster.update(raw);
            hash.update((id.len() as u16).to_be_bytes());
            hash.update(id.as_bytes());
            hash.update(raw);
            public_keys.insert(id, public);
        }
        Ok(Self {
            genesis,
            terminal,
            threshold,
            public_keys,
            session: hash.finalize().into(),
            commitment: roster.finalize().into(),
            successor: None,
        })
    }
    pub fn roster_commitment(&self) -> [u8; 32] {
        self.commitment
    }
    pub fn successor_height(&self) -> Option<u32> {
        self.successor.as_ref().map(|(height, _)| *height)
    }
    pub fn genesis(&self) -> [u8; 32] {
        self.genesis
    }
    pub fn terminal(&self) -> [u8; 32] {
        self.terminal
    }
    pub fn session(&self) -> [u8; 32] {
        self.session
    }

    pub fn verify(&self, height: u32, header_hash: &[u8; 32], bytes: &[u8]) -> Result<(), String> {
        if let Some((start, next)) = &self.successor {
            if height >= *start {
                return next.verify(height, header_hash, bytes);
            }
        }

        if height <= TERMINAL_HEIGHT || bytes.len() > MAX_BYTES {
            return Err("invalid SCP height or proof size".into());
        }
        let cert: Certificate = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let value = hex::encode(header_hash);
        if cert.slot != height
            || cert.value != value
            || cert.envelopes.len() < usize::from(self.threshold)
            || cert.envelopes.len() > self.public_keys.len()
        {
            return Err("SCP certificate does not cover the required block or quorum".into());
        }
        let session = hex::encode(self.session);
        let mut signers = BTreeSet::new();
        for env in cert.envelopes {
            let wire = STANDARD
                .decode(env.statement)
                .map_err(|_| "invalid SCP statement encoding")?;
            if wire.len() > 16 * 1024 {
                return Err("oversized SCP statement".into());
            }
            let s: Statement = serde_json::from_slice(&wire).map_err(|e| e.to_string())?;
            let key = self
                .public_keys
                .get(&s.sender)
                .ok_or("untrusted SCP signer")?;
            if s.network != NETWORK
                || s.session != session
                || s.slot != height
                || s.phase != "externalize"
                || s.topic.commit.value != value
                || s.topic.commit.counter == 0
                || s.topic.high < s.topic.commit.counter
                || s.quorum.threshold != self.threshold - 1
                || !s
                    .quorum
                    .members
                    .iter()
                    .map(|m| &m.node_id)
                    .eq(self.public_keys.keys().filter(|name| *name != &s.sender))
                || !signers.insert(s.sender.clone())
            {
                return Err("invalid SCP externalize statement".into());
            }
            if serde_json::to_vec(&s).map_err(|e| e.to_string())? != wire {
                return Err("noncanonical SCP statement".into());
            }
            let sig: [u8; 3309] = STANDARD
                .decode(env.signature)
                .map_err(|_| "invalid SCP signature encoding")?
                .try_into()
                .map_err(|_| "expected ML-DSA-65 signature")?;
            if !key.verify(&wire, &sig, CONTEXT) {
                return Err("invalid SCP ML-DSA-65 signature".into());
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate {
    slot: u32,
    value: String,
    envelopes: Vec<Envelope>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    statement: String,
    signature: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Statement {
    network: String,
    session: String,
    slot: u32,
    sender: String,
    quorum: Quorum,
    phase: String,
    topic: Topic,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Quorum {
    threshold: u16,
    members: Vec<Member>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Member {
    node_id: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Topic {
    #[serde(rename = "C")]
    commit: Ballot,
    #[serde(rename = "HN")]
    high: u32,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Ballot {
    #[serde(rename = "N")]
    counter: u32,
    #[serde(rename = "X")]
    value: String,
}
