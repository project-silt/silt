//! Verify arbitrarily long post-terminal history using bounded memory.
use super::*;
use std::io::BufRead;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    header: Header,
    certificate: Option<Value>,
}

pub(crate) fn verify_history(path: &str, target: u32, mut reader: impl BufRead) -> Result<Value> {
    let anchor = load_anchor(path)?;
    if target <= LAST_MINED {
        return Err("target must follow the terminal block".into());
    }
    let mut hash = H256::from(anchor.terminal());
    let mut state = H256::zero();
    let mut line = Vec::new();
    for height in LAST_MINED + 1..=target {
        line.clear();
        const LIMIT: u64 = 2 * 1024 * 1024;
        let size = (&mut reader).take(LIMIT + 1).read_until(b'\n', &mut line)?;
        if size == 0 || size as u64 > LIMIT {
            return Err("missing or oversized header record".into());
        }
        let e: Entry = serde_json::from_slice(&line)?;
        if e.header.number != height || e.header.parent_hash != hash {
            return Err("broken SCP ancestry".into());
        }
        hash = e.header.hash();
        state = e.header.state_root;
        // The outgoing quorum attests the parent immediately before a change.
        // The final certificate commits to every preceding hash in this stream.
        let boundary = height
            .checked_add(1)
            .is_some_and(|h| anchor.rotations().any(|start| h == start));
        if let Some(cert) = e.certificate {
            anchor.verify(height, &hash.0, &serde_json::to_vec(&cert)?)?;
        } else if height == target || boundary {
            return Err("missing required quorum certificate".into());
        }
    }
    if !reader.fill_buf()?.is_empty() {
        return Err("unexpected records beyond requested height".into());
    }
    Ok(
        json!({"height":target,"block":hash,"stateRoot":state,"headersChecked":target-LAST_MINED,
        "genesis":hex::encode(anchor.genesis()),"terminal":hex::encode(anchor.terminal())}),
    )
}
