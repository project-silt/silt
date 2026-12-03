//! Exchange first-checkpoint ratifications only after ordinary fork choice has
//! rejected an otherwise valid history for insufficient mining work.
use crate::{
    agreement,
    chain::{Chain, RatificationRequest, Result},
    decode, http, lock, Node, Shared,
};
use codec::{DecodeAll, Encode};
use serde_json::{json, Value};
use silt_consensus::{
    checkpoint::{self, Committee, Ratification, RatificationCertificate},
    Account, Hash,
};
use std::{fs, io::Write, path::PathBuf};

fn proof_file(chain: &Chain, source: &Hash, target: &Hash) -> PathBuf {
    chain.votes_dir().join(format!(
        "{}-{}.ratification",
        hex::encode(source),
        hex::encode(target)
    ))
}

fn read(
    chain: &Chain,
    source: &Hash,
    target: &Hash,
) -> Result<(RatificationCertificate, Vec<Account>)> {
    let bytes = fs::read(proof_file(chain, source, target)).map_err(|e| e.to_string())?;
    let (cert, members) =
        <(RatificationCertificate, Vec<(Account, u64)>)>::decode_all(&mut &bytes[..])
            .map_err(|e| e.to_string())?;
    if cert.statement.source.genesis != chain.genesis
        || cert.statement.source.anchor != *source
        || cert.statement.target.hash != *target
    {
        return Err("archived ratification belongs to another history".into());
    }
    // Re-derive the displayed accounts from the actual signed votes. A
    // receiving peer always uses its own electorate when authorizing import.
    let committee = Committee {
        equal_votes: false,
        members: &members,
        min_signers: chain.config.min_signers,
        min_stake: chain.config.min_signing_stake,
    };
    let signers = checkpoint::check_ratification(&cert.statement, &cert, &committee)?;
    Ok((cert, signers))
}

/// A fresh node syncing from genesis follows the certified chain normally. A
/// peer with a competing election can request its specific proof even after
/// the original ratifiers disconnect.
pub fn archived(chain: &Chain, source: &Hash) -> Result<Value> {
    if !chain.config.bootstrap_ratification || chain.finalized() == 0 {
        return Err("no finalized bootstrap ratification".into());
    }
    let h = chain.config.bootstrap_height + 2;
    let target = chain.header(h).ok_or("missing first checkpoint")?.hash().0;
    let (cert, signers) = read(chain, source, &target)?;
    Ok(json!({
        "sourceAnchor":hex::encode(source), "targetAnchor":hex::encode(cert.statement.target_anchor),
        "targetHeight":h, "targetHash":hex::encode(target),
        "signers":signers.iter().map(hex::encode).collect::<Vec<_>>(),
        "certificate":hex::encode(cert.encode())
    }))
}

pub fn vote(node: &mut Node, request: &RatificationRequest) -> Result<Value> {
    let signer = node
        .signer
        .as_ref()
        .ok_or("observer has no ratification key")?;
    let vote = node.chain.ratification_vote(request, signer)?;
    Ok(json!(hex::encode(vote.encode())))
}

pub fn obtain(
    shared: &Shared,
    peers: &[http::Peer],
    port: http::Peer,
    request: &RatificationRequest,
) -> Result<RatificationCertificate> {
    let st = &request.statement;
    let (members, min_signers, min_stake) = {
        let node = lock(shared);
        let c = node.chain.ratification_committee(st)?;
        if let Ok((cached, _)) = read(&node.chain, &st.source.anchor, &st.target.hash) {
            if checkpoint::check_ratification(st, &cached, &c).is_ok() {
                return Ok(cached);
            }
        }
        (c.members.to_vec(), c.min_signers, c.min_stake)
    };
    let c = Committee {
        equal_votes: false,
        members: &members,
        min_signers,
        min_stake,
    };
    let path = format!("/bootstrap-ratification/{}", hex::encode(st.source.anchor));
    if let Ok(cert) = http::get(port, &path).and_then(|r| decode(&r["certificate"])) {
        if checkpoint::check_ratification(st, &cert, &c).is_ok() {
            return Ok(cert);
        }
    }
    let mine = vote(&mut lock(shared), request);
    let bytes = request.encode();
    let votes = agreement::collect_replies(
        shared,
        peers,
        &c,
        mine,
        move |peer| http::post(peer, "/bootstrap-ratification/vote", &bytes),
        |v| checkpoint::check_ratification_vote(st, v, &c),
    );
    let cert = RatificationCertificate {
        statement: st.clone(),
        votes,
    };
    checkpoint::check_ratification(st, &cert, &c)?;
    Ok(cert)
}

/// Publish the source authorization before the node can lose its source
/// state in the canonical database. Import verifies it again. A crash
/// between the two atomic renames leaves a reusable, independently signed proof.
pub fn archive(
    chain: &Chain,
    expected: &Ratification,
    cert: &RatificationCertificate,
) -> Result<()> {
    let committee = chain.ratification_committee(expected)?;
    checkpoint::check_ratification(expected, cert, &committee)?;
    let path = proof_file(chain, &expected.source.anchor, &expected.target.hash);
    let staging = path.with_extension("ratification-new");
    let bytes = (cert, committee.members).encode();
    fs::File::create(&staging)
        .and_then(|mut f| {
            f.write_all(&bytes)?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(staging, path))
        .and_then(|()| fs::File::open(chain.votes_dir())?.sync_all())
        .map_err(|e| e.to_string())
}
