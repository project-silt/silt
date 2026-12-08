//! `measure-consensus-bytes`: what Silt slots and Silt finality add to stored blocks.
//!
//! Counts, for blocks `--from..=--to` of the local database: pre-digests, seals,
//! committee-change logs, `note_finality` and `check_in` extrinsics, other consensus
//! extrinsics (equivocation reports, re-draws), and stored justifications; then scales to
//! a day of 3 s slots (28,800 blocks). Gossip bytes are not stored; they are read from the
//! `silt_finality_gossip_bytes_total` Prometheus counter.

use codec::{Decode, Encode};
use node_subtensor_runtime::{RuntimeCall, UncheckedExtrinsic, opaque::Block};
use sc_cli::{CliConfiguration, DatabaseParams, PruningParams, SharedParams};
use sc_client_api::{BlockBackend, HeaderBackend};
use sp_runtime::{DigestItem, traits::Header as _};
use sp_silt_consensus::{SILT_ENGINE_ID, SILT_FINALITY_ENGINE_ID};

#[derive(Debug, Clone, clap::Parser)]
pub struct MeasureCmd {
    /// First block.
    #[arg(long, default_value_t = 1)]
    pub from: u32,
    /// Last block (default: best).
    #[arg(long)]
    pub to: Option<u32>,
    #[allow(missing_docs)]
    #[clap(flatten)]
    pub shared_params: SharedParams,
    #[allow(missing_docs)]
    #[clap(flatten)]
    pub database_params: DatabaseParams,
    #[allow(missing_docs)]
    #[clap(flatten)]
    pub pruning_params: PruningParams,
}

impl CliConfiguration for MeasureCmd {
    fn shared_params(&self) -> &SharedParams {
        &self.shared_params
    }
    fn database_params(&self) -> Option<&DatabaseParams> {
        Some(&self.database_params)
    }
    fn pruning_params(&self) -> Option<&PruningParams> {
        Some(&self.pruning_params)
    }
}

/// Totals by kind.
#[derive(Default, Debug, Clone, serde::Serialize)]
pub struct ConsensusBytes {
    pub blocks: u64,
    pub pre_digest: u64,
    pub seal: u64,
    pub change_logs: u64,
    pub note_finality: u64,
    pub note_finality_count: u64,
    pub check_in: u64,
    pub check_in_count: u64,
    pub other_consensus_extrinsics: u64,
    pub justifications: u64,
    pub justification_count: u64,
}

impl ConsensusBytes {
    pub fn total(&self) -> u64 {
        self.pre_digest
            + self.seal
            + self.change_logs
            + self.note_finality
            + self.check_in
            + self.other_consensus_extrinsics
            + self.justifications
    }

    /// Scale to 28,800 blocks (one day of 3 s slots).
    pub fn per_day(&self) -> f64 {
        if self.blocks == 0 {
            return 0.0;
        }
        self.total() as f64 * 28_800.0 / self.blocks as f64
    }
}

pub fn measure<C>(client: &C, from: u32, to: u32) -> Result<ConsensusBytes, String>
where
    C: HeaderBackend<Block> + BlockBackend<Block>,
{
    let mut out = ConsensusBytes::default();
    for n in from..=to {
        let Some(hash) = client.hash(n).map_err(|e| e.to_string())? else { break };
        let header = client.header(hash).map_err(|e| e.to_string())?.ok_or("missing header")?;
        out.blocks += 1;
        for item in header.digest().logs() {
            let len = item.encoded_size() as u64;
            match item {
                DigestItem::PreRuntime(id, _) if *id == SILT_ENGINE_ID => out.pre_digest += len,
                DigestItem::Seal(id, _) if *id == SILT_ENGINE_ID => out.seal += len,
                DigestItem::Consensus(id, _) if *id == SILT_FINALITY_ENGINE_ID => out.change_logs += len,
                _ => {}
            }
        }
        if let Some(body) = client.block_body(hash).map_err(|e| e.to_string())? {
            for xt in body {
                let raw = xt.encode();
                let len = raw.len() as u64;
                let Ok(ux) = UncheckedExtrinsic::decode(&mut &raw[..]) else { continue };
                match sp_runtime::traits::ExtrinsicCall::call(&ux) {
                    RuntimeCall::Seats(pallet_silt_seats::Call::note_finality { .. }) => {
                        out.note_finality += len;
                        out.note_finality_count += 1;
                    }
                    RuntimeCall::Seats(pallet_silt_seats::Call::check_in { .. }) => {
                        out.check_in += len;
                        out.check_in_count += 1;
                    }
                    RuntimeCall::Seats(_) => out.other_consensus_extrinsics += len,
                    _ => {}
                }
            }
        }
        if let Some(j) = client.justifications(hash).map_err(|e| e.to_string())? {
            if let Some(data) = j.get(SILT_FINALITY_ENGINE_ID) {
                out.justifications += data.len() as u64;
                out.justification_count += 1;
            }
        }
    }
    Ok(out)
}

impl MeasureCmd {
    pub fn run<C>(&self, client: std::sync::Arc<C>) -> sc_cli::Result<()>
    where
        C: HeaderBackend<Block> + BlockBackend<Block>,
    {
        let to = self.to.unwrap_or(client.info().best_number);
        let m = measure(&*client, self.from, to).map_err(sc_cli::Error::Input)?;
        let report = serde_json::json!({
            "from": self.from,
            "to": to,
            "bytes": m,
            "total": m.total(),
            "perDay28800Blocks": m.per_day(),
        });
        println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
        Ok(())
    }
}
