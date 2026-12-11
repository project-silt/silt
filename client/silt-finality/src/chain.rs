//! Chain access for the voters: ancestry, vote targets, finalization and reports.

use crate::{LOG_TARGET, Number};
use codec::{Decode, Encode};
use sc_client_api::{AuxStore, Backend, BlockBackend, Finalizer, HeaderBackend};
use sc_transaction_pool_api::OffchainTransactionPoolFactory;
use sp_api::{ApiExt, ProvideRuntimeApi};
use sp_blockchain::HeaderMetadata;
use sp_core::H256;
use sp_runtime::traits::{Block as BlockT, Header as HeaderT};
use sp_silt_consensus::{
    FinalityCertificate, SILT_FINALITY_ENGINE_ID, SetId, SiltConsensusApi, VoteEquivocationProof,
    find_consensus_log, find_pre_digest,
};
use std::{marker::PhantomData, sync::Arc};

/// Aux key of the newest finality certificate.
pub const LATEST_CERT_KEY: &[u8] = b"silt-finality/latest-cert";

/// How many blocks behind the best block voters aim.
pub const VOTE_DEPTH: u32 = 1;

/// Where a vote target sits relative to this node's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetCheck {
    /// On the finalized chain (an ancestor of, or descendant of, the finalized block).
    Ok,
    /// Not imported yet.
    Unknown,
    /// On a fork that conflicts with the finalized block: never feed it to the voter
    /// (its vote graph would fail on it).
    Conflict,
}

/// What the voters need from the chain.
pub trait ChainAccess: Send + Sync + 'static {
    /// Check a vote target before it reaches the voter.
    fn vote_target(&self, _hash: H256, _number: Number) -> TargetCheck {
        TargetCheck::Ok
    }

    /// Ask the network for the fork that ends in `hash` (a vote target this node has not
    /// imported, typically a block from the losing side of a network split), as GRANDPA does.
    fn request_fork(&self, _hash: H256, _number: Number) {}
    /// Blocks strictly between `base` and `block`, newest first (GRANDPA's `ancestry`).
    fn ancestry(&self, base: H256, block: H256) -> Result<Vec<H256>, finality_grandpa::Error>;
    /// The block to vote for on the best chain containing `base`.
    fn best_chain_containing(&self, base: H256) -> Option<(H256, Number)>;
    /// Finalize `hash` (idempotent). Returns the set id that votes after this block.
    fn finalize(&self, hash: H256, number: Number, cert: &FinalityCertificate) -> Result<SetId, String>;
    /// Report a vote equivocation on chain.
    fn report_vote_equivocation(&self, proof: VoteEquivocationProof);
    /// Has this node imported the block? A commit for a block it has not imported is dropped
    /// (R8-M1) rather than failing the voter.
    fn has_block(&self, _hash: H256) -> bool {
        true
    }
    /// Does a commit for this block need gossiping at once (a committee change block)?
    fn wants_commit(&self, _number: Number) -> bool {
        false
    }
}

/// [`ChainAccess`] over a Substrate client.
pub struct ClientChain<B: BlockT, BE, C> {
    pub client: Arc<C>,
    pub pool: Option<OffchainTransactionPoolFactory<B>>,
    fork_request: std::sync::OnceLock<ForkRequest>,
    /// Serializes `apply_finality` (R8-L1): block import and the voter may finalize at once,
    /// and a stepped finalization must not interleave with another.
    finalize_lock: parking_lot::Mutex<()>,
    _p: PhantomData<BE>,
}

/// Asks sync for a block on a fork this node does not have.
pub type ForkRequest = Box<dyn Fn(H256, Number) + Send + Sync>;

impl<B, BE, C> ClientChain<B, BE, C>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    pub fn new(client: Arc<C>, pool: Option<OffchainTransactionPoolFactory<B>>) -> Self {
        Self { client, pool, fork_request: std::sync::OnceLock::new(), finalize_lock: parking_lot::Mutex::new(()), _p: PhantomData }
    }

    /// Set once the network exists (the chain is built before it).
    pub fn set_fork_request(&self, f: ForkRequest) {
        let _ = self.fork_request.set(f);
    }

    /// The set that votes after the finalized block `hash`: the pending set if its change
    /// block is final, else the current one; a forced change on the best chain wins.
    pub fn derived_set(&self, hash: H256, number: Number) -> Option<SetId> {
        // One `ApiRef` per block: sp_api refuses calls at a second block on the same handle.
        let st = self.client.runtime_api().finality_state(hash).ok()?;
        let mut set = match st.pending_change {
            Some((s, b)) if b <= number => s,
            _ => st.current_set_id,
        };
        let best = self.client.info().best_hash;
        if let Ok(b) = self.client.runtime_api().finality_state(best) {
            if let Some((s, _, _)) = b.last_forced {
                set = set.max(s);
            }
        }
        Some(set)
    }

    /// Store the newest certificate in aux.
    pub fn store_latest(&self, cert: &FinalityCertificate) {
        let _ = self.client.insert_aux(&[(LATEST_CERT_KEY, cert.encode().as_slice())], &[]);
    }

    pub fn load_latest(&self) -> Option<FinalityCertificate> {
        let raw = self.client.get_aux(LATEST_CERT_KEY).ok()??;
        FinalityCertificate::decode(&mut &raw[..]).ok()
    }

    /// Does this block carry a committee change log?
    pub fn is_change_block(&self, hash: H256) -> bool {
        self.client
            .header(hash)
            .ok()
            .flatten()
            .is_some_and(|h| find_consensus_log(h.digest().logs()).is_some())
    }

    fn epoch_of(&self, header: &B::Header) -> Option<u64> {
        let slot = find_pre_digest(header.digest().logs())?.slot;
        let clock = self.client.runtime_api().clock(*header.parent_hash()).ok()?;
        let genesis = if clock.genesis_slot == 0 { slot } else { clock.genesis_slot };
        Some(slot.saturating_sub(genesis) / clock.epoch_length.max(1))
    }

    /// Finalize with an optional stored justification.
    pub fn apply_finality(&self, hash: H256, number: Number, cert: &FinalityCertificate) -> Result<(), String> {
        let _serial = self.finalize_lock.lock();
        if number <= self.client.info().finalized_number {
            return Ok(());
        }
        let header = self
            .client
            .header(hash)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("unknown block {hash:?}"))?;
        // Which blocks keep their justification is decided from the chain alone (rc8): the
        // previous finalized block and this one. It used to depend on an in-memory "last
        // justified epoch" that a restart reset, so a young testnet (one 4,800-slot epoch)
        // kept justifications only at #8 and at the first block finalized after the rc7
        // restart, #2698, and a syncing node finalized nothing in between.
        let change = find_consensus_log(header.digest().logs()).is_some();
        let prev = self.client.info();
        let prev_epoch = self.client.header(prev.finalized_hash).ok().flatten().and_then(|h| self.epoch_of(&h));
        let justify = keeps_justification(change, (prev.finalized_number, prev_epoch), (number, self.epoch_of(&header)));
        let justification = justify.then(|| (SILT_FINALITY_ENGINE_ID, cert.encode()));
        // rc8b: finalize a long jump in steps of FINALITY_STEP blocks. One finalize_block call
        // canonicalises the whole route in a single database commit and sends the whole tree
        // route to the transaction pool; a 3,316-block jump at the testnet tip added about
        // 0.16 MB per block on top of the unfinalized state and ran a 3 GB node out of memory.
        // Whether the target keeps its justification is decided above, from the original
        // finalized block, so the steps change nothing about which justifications are stored.
        if number.saturating_sub(prev.finalized_number) > FINALITY_STEP {
            let route = sp_blockchain::tree_route(&*self.client, prev.finalized_hash, hash).map_err(|e| e.to_string())?;
            if route.common_block().hash != prev.finalized_hash {
                return Err(format!("#{number} does not descend from the finalized block"));
            }
            let enacted = route.enacted();
            for n in finality_steps(prev.finalized_number, number) {
                if n <= self.client.info().finalized_number {
                    continue;
                }
                let Some(step) = enacted.iter().find(|b| b.number == n) else { continue };
                self.client.finalize_block(step.hash, None, true).map_err(|e| e.to_string())?;
            }
        }
        self.client
            .finalize_block(hash, justification, true)
            .map_err(|e| e.to_string())?;
        self.store_latest(cert);
        log::debug!(target: LOG_TARGET, "finalized #{number} ({hash:?}) set {} round {}", cert.set_id, cert.round);
        Ok(())
    }
}

impl<B, BE, C> ChainAccess for ClientChain<B, BE, C>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    fn ancestry(&self, base: H256, block: H256) -> Result<Vec<H256>, finality_grandpa::Error> {
        if base == block {
            return Err(finality_grandpa::Error::NotDescendent);
        }
        let route = sp_blockchain::tree_route(&*self.client, base, block)
            .map_err(|_| finality_grandpa::Error::NotDescendent)?;
        if route.common_block().hash != base {
            return Err(finality_grandpa::Error::NotDescendent);
        }
        let enacted = route.enacted();
        let mut out: Vec<H256> = enacted.iter().map(|b| b.hash).collect();
        out.pop(); // `block` itself
        out.reverse();
        Ok(out)
    }

    fn best_chain_containing(&self, base: H256) -> Option<(H256, Number)> {
        let info = self.client.info();
        let base_number = *self.client.header(base).ok()??.number();
        let best = info.best_hash;
        let on_best = best == base
            || sp_blockchain::tree_route(&*self.client, base, best)
                .is_ok_and(|r| r.common_block().hash == base);
        if !on_best {
            return Some((base, base_number));
        }
        // Vote one block behind the tip: peers have almost surely imported it (blocks take
        // well under a slot to spread), and a vote for a block a peer lacks is retried for
        // 5 s rather than lost. One block back keeps finality lag near one round.
        let mut target = info.best_number.saturating_sub(VOTE_DEPTH).max(base_number);
        // Never vote past a pending committee change: the old set must finalize it first.
        if let Ok(st) = self.client.runtime_api().finality_state(best) {
            if let Some((_, b)) = st.pending_change {
                if b > base_number {
                    target = target.min(b);
                }
            }
        }
        let hash = self.client.hash(target).ok()??;
        Some((hash, target))
    }

    fn finalize(&self, hash: H256, number: Number, cert: &FinalityCertificate) -> Result<SetId, String> {
        self.apply_finality(hash, number, cert)?;
        let info = self.client.info();
        self.derived_set(info.finalized_hash, info.finalized_number)
            .ok_or_else(|| "no finality state".to_string())
    }

    fn report_vote_equivocation(&self, proof: VoteEquivocationProof) {
        let best = self.client.info().best_hash;
        let mut api = self.client.runtime_api();
        if let Some(pool) = &self.pool {
            api.register_extension(pool.offchain_transaction_pool(best));
        }
        match api.submit_vote_equivocation_report(best, proof) {
            Ok(true) => log::info!(target: LOG_TARGET, "vote equivocation report submitted"),
            // `false`: the pool refused the report, normally because another node's report
            // for the same seat is pending or already on chain (see silt_slots.rs).
            Ok(false) => log::info!(
                target: LOG_TARGET,
                "vote equivocation already reported (pending or on chain); this node's copy was not needed"
            ),
            Err(e) => log::warn!(target: LOG_TARGET, "vote equivocation report failed: {e:?}"),
        }
    }

    fn has_block(&self, hash: H256) -> bool {
        self.client.header(hash).ok().flatten().is_some()
    }

    fn wants_commit(&self, number: Number) -> bool {
        self.client.hash(number).ok().flatten().is_some_and(|h| self.is_change_block(h))
    }

    fn request_fork(&self, hash: H256, number: Number) {
        if let Some(f) = self.fork_request.get() {
            f(hash, number);
        }
    }

    fn vote_target(&self, hash: H256, number: Number) -> TargetCheck {
        match self.client.header(hash) {
            Ok(Some(_)) => {}
            _ => return TargetCheck::Unknown,
        }
        let info = self.client.info();
        if number <= info.finalized_number {
            return if self.client.hash(number).ok().flatten() == Some(hash) { TargetCheck::Ok } else { TargetCheck::Conflict };
        }
        match sp_blockchain::tree_route(&*self.client, info.finalized_hash, hash) {
            Ok(r) if r.common_block().hash == info.finalized_hash => TargetCheck::Ok,
            _ => TargetCheck::Conflict,
        }
    }
}

/// A justification is kept at least every this many blocks, whatever the epoch length (rc8b).
/// It bounds what a node syncing from genesis holds in memory: until a justification finalizes
/// them, every imported block keeps its state changes in memory (about 1 MB a block on the
/// testnet; 256 blocks is about 250 MB). Raise it when the committee grows. Storage cost, one
/// justification per 256 blocks (about 340 a day at 3-second blocks), by committee size:
/// 1 member about 3.4 KB each, 1.1 MB a day; 16 members about 55 KB, 19 MB a day;
/// 150 members about 500 KB, 170 MB a day.
pub const JUSTIFICATION_PERIOD: Number = 256;

/// The largest number of blocks finalized by one `finalize_block` call (rc8b): longer jumps
/// are finalized in steps of this size (see `apply_finality`).
pub const FINALITY_STEP: Number = 256;

/// The intermediate heights at which a jump from `from` to `to` is finalized: every
/// [`FINALITY_STEP`] blocks after `from`, strictly below `to` (the target is finalized last).
pub fn finality_steps(from: Number, to: Number) -> Vec<Number> {
    let mut out = Vec::new();
    let mut n = from.saturating_add(FINALITY_STEP);
    while n < to {
        out.push(n);
        n = n.saturating_add(FINALITY_STEP);
    }
    out
}

/// Whether finalizing `new` (from the previous finalized block `prev`) keeps its justification:
/// a committee change, the first finalized block of a new epoch, or the first past a multiple
/// of [`JUSTIFICATION_PERIOD`]. Every input comes from the chain, so restarts change nothing.
///
/// A previous block with no known epoch (`prev.1` is `None`: genesis, or a header whose epoch
/// could not be read) keeps the justification whenever the new block has one. That can only
/// store an extra justification, never drop one.
pub fn keeps_justification(change: bool, prev: (Number, Option<u64>), new: (Number, Option<u64>)) -> bool {
    let new_epoch = matches!((prev.1, new.1), (Some(p), Some(n)) if n > p) || (prev.1.is_none() && new.1.is_some());
    let new_period = new.0 / JUSTIFICATION_PERIOD > prev.0 / JUSTIFICATION_PERIOD;
    change || new_epoch || new_period
}

#[cfg(test)]
mod justification_tests {
    use super::*;

    #[test]
    fn justifications_follow_the_chain_not_the_process() {
        // Same epoch, same period: none.
        assert!(!keeps_justification(false, (8, Some(0)), (9, Some(0))));
        // A restart cannot add or drop one: the inputs are the chain's.
        assert!(!keeps_justification(false, (2_697, Some(0)), (2_698, Some(0))));
        // The first finalized block of a new epoch, even after a jump over several.
        assert!(keeps_justification(false, (4_000, Some(0)), (4_001, Some(1))));
        assert!(keeps_justification(false, (10, Some(0)), (9_000, Some(3))));
        // At least every JUSTIFICATION_PERIOD blocks inside one long epoch.
        assert_eq!(JUSTIFICATION_PERIOD, 256);
        assert!(keeps_justification(false, (255, Some(0)), (256, Some(0))));
        assert!(keeps_justification(false, (200, Some(0)), (300, Some(0))));
        assert!(!keeps_justification(false, (256, Some(0)), (511, Some(0))));
        // Committee changes always.
        assert!(keeps_justification(true, (8, Some(0)), (9, Some(0))));
        // The first block finalized after genesis (no epoch yet before it).
        assert!(keeps_justification(false, (0, None), (1, Some(0))));
    }

    #[test]
    fn a_3000_block_jump_is_finalized_in_256_block_steps() {
        // #4,741 to #7,741, as at the testnet tip: 11 steps, then the target.
        let steps = finality_steps(4_741, 7_741);
        assert_eq!(steps.len(), 11);
        let mut last = 4_741;
        for n in steps.iter().copied().chain([7_741]) {
            assert!(n > last && n - last <= FINALITY_STEP, "step {last} -> {n}");
            last = n;
        }
        // Short jumps need no steps; an exact multiple does not finalize the target twice.
        assert!(finality_steps(10, 266).is_empty());
        assert_eq!(finality_steps(0, 512), vec![256]);
    }
}
