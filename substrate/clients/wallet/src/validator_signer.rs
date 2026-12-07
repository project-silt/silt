//! Sign bounded SCP statements while the seed stays inside the encrypted wallet.
use super::{keys, Result, Signer, Value, json};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use silt_consensus::scp::Anchor;
use std::{fs, io::Write, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    password: String,
    anchor: Value,
    height: u32,
    value: String,
    statement: Option<String>,
}

pub fn sign(path: &str, journal: &Path, request: Request) -> Result<Value> {
    let anchor = Anchor::from_json(&serde_json::to_vec(&request.anchor)?)?;
    if request.height <= 400_000 {
        return Err("expected a post-mining consensus slot".into());
    }
    let value: [u8;32] = hex::decode(&request.value)?.try_into().map_err(|_| "invalid slot value")?;
    let password = zeroize::Zeroizing::new(request.password);
    keys::with_work_seed(path, &password, |seed| {
        let signer = Signer::from_seed(seed);
        if request.statement.is_none() {
            if value != anchor.terminal() {
                return Err("attendance must name the finalized parent".into());
            }
            let vote = signer.sign_scp_attendance(&anchor.genesis(), request.height - 1, &value);
            return Ok((signer.account(), json!({"pk":STANDARD.encode(vote.public_key),"sig":STANDARD.encode(vote.signature)})));
        }
        let raw = hex::decode(request.statement.as_ref().unwrap())?;
        if raw.len() > 65536 { return Err("oversized signing statement".into()); }
        let statement: Value = serde_json::from_slice(&raw)?;
        if statement["slot"].as_u64() != Some(u64::from(request.height))
            || statement["session"].as_str() != Some(hex::encode(anchor.session()).as_str())
            || statement["phase"].as_str() != Some("externalize")
        {
            return Err("statement does not match the supplied consensus slot".into());
        }
        fs::create_dir_all(journal)?;
        let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(journal.join("signer.lock"))?;
        lock.lock()?;
        let filename = journal.join(format!("{}-{}-{}.statement",
            hex::encode(anchor.genesis()), hex::encode(signer.account()), request.height));
        // Validate the complete canonical statement and signer against the pinned quorum
        // before publishing its durable decision.
        let vote = signer.sign_scp_externalize(&raw);
        let certificate = json!({"slot":request.height,"value":hex::encode(value),
            "envelopes":[{"statement":STANDARD.encode(&raw),"signature":STANDARD.encode(&vote.signature)}]});
        anchor.verify(request.height, &value, &serde_json::to_vec(&certificate)?)?;
        if filename.exists() {
            if fs::read(&filename)? != raw { return Err("refusing a second value for this consensus height".into()); }
        } else {
            let pending = journal.join("pending.statement");
            match fs::remove_file(&pending) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => (),
            }
            let mut file = fs::OpenOptions::new().create_new(true).write(true).open(&pending)?;
            file.write_all(&raw)?;
            file.sync_all()?;
            fs::hard_link(&pending,&filename)?;
            fs::File::open(journal)?.sync_all()?;
            fs::remove_file(pending)?;
        }
        Ok((signer.account(), json!({"signature":STANDARD.encode(vote.signature)})))
    })
}
