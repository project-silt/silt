//! Every received action is replayed by the runtime before local admission.
use super::*;

pub(super) const POOL_LIMIT: usize = silt_runtime::MAX_BLOCK_TRANSACTIONS;

impl Chain {
    fn preview<'a>(
        &self,
        candidates: impl Iterator<Item = &'a SignedTx>,
        strict: bool,
    ) -> Result<Vec<SignedTx>> {
        if !self.pool_open() {
            return if strict {
                Err("mining transaction pool is closed".into())
            } else {
                Ok(vec![])
            };
        }
        let parent = self.states.last().expect("genesis");
        let mut overlay = OverlayedChanges::default();
        let mut ext = Ext::new(&mut overlay, &parent.trie, None, VERSION);
        sp_externalities::set_and_run_with_externalities(&mut ext, || {
            if self.transaction_pos() {
                silt_runtime::preview_pos_actions(&self.genesis, candidates, strict)
            } else {
                silt_runtime::preview_mining_actions(
                    &self.genesis,
                    candidates.filter(|tx| self.check_local_staking(&tx.action).is_ok()),
                    strict,
                )
            }
        })
    }

    pub(super) fn valid_pool<'a>(
        &self,
        candidates: impl Iterator<Item = &'a SignedTx>,
    ) -> Result<Vec<SignedTx>> {
        // Runtime writes during preview live only in the discarded overlay.
        self.preview(candidates, false)
    }

    pub fn pool_hash(&self) -> H256 {
        BlakeTwo256::hash_of(&self.pending)
    }

    pub fn pool_summary(&self) -> Value {
        json!({"genesis":hex::encode(self.genesis), "height":self.height(), "count":self.pending.len(), "hash":hex::encode(self.pool_hash())})
    }

    pub fn pending_for_peer(
        &self,
        received: &[SignedTx],
        skip: usize,
        limit: usize,
    ) -> Vec<SignedTx> {
        self.pending
            .iter()
            .filter(|tx| !received.contains(tx))
            .skip(skip)
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn pending_wire(&self, expected: H256) -> Result<String> {
        if self.pool_hash() != expected {
            return Err("transaction pool changed".into());
        }
        Ok(hex::encode(self.pending.encode()))
    }

    pub fn submit(&mut self, tx: SignedTx) -> Result<()> {
        self.check_local_staking(&tx.action)?;
        if self.pending.contains(&tx) {
            return Ok(());
        }
        if self.pending.len() >= POOL_LIMIT {
            return Err("transaction pool is full".into());
        }
        let next = self.preview(self.pending.iter().chain(std::iter::once(&tx)), true)?;
        self.store
            .save(self, self.height() as usize, &[], &next, false)?;
        self.pending = next;
        Ok(())
    }

    pub fn merge_pool(&mut self, received: &[SignedTx]) -> Result<()> {
        if !self.pool_open() || received.is_empty() || self.pending.len() == POOL_LIMIT {
            return Ok(());
        }
        if received.len() > POOL_LIMIT {
            return Err("peer transaction pool exceeds capacity".into());
        }
        let incoming: Vec<_> = received
            .iter()
            .filter(|t| !self.pending.contains(t))
            .collect();
        if incoming.is_empty() {
            return Ok(());
        }
        let next = self.valid_pool(self.pending.iter().chain(incoming))?;
        if next != self.pending {
            self.store
                .save(self, self.height() as usize, &[], &next, false)?;
            self.pending = next;
        }
        Ok(())
    }

    pub fn queue(&mut self, signer: &Signer, action: Action) -> Result<()> {
        let owner = signer.account();
        let tip = self.states.last().expect("genesis");
        let base = tip
            .ledger
            .nonces
            .iter()
            .find(|(id, _)| *id == owner)
            .map_or(0, |(_, n)| *n);
        let queued = self
            .pending
            .iter()
            .filter(|tx| silt_consensus::account_id(&tx.auth.public_key) == owner)
            .count();
        let nonce = base.checked_add(queued as u64).ok_or("nonce overflow")?;
        let auth = signer.sign_action(&self.genesis, &(nonce, &action).encode());
        self.submit(SignedTx {
            nonce,
            action,
            auth,
        })
    }
}
