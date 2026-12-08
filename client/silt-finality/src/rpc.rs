//! `siltConsensus_*` RPC methods.

use crate::{Number, chain::ClientChain, environment::Shared, keystore::SeatKeystore};
use codec::Encode;
use futures::StreamExt;
use jsonrpsee::{
    PendingSubscriptionSink, SubscriptionMessage,
    core::{RpcResult, SubscriptionResult, async_trait},
    proc_macros::rpc,
    types::ErrorObjectOwned,
};
use sc_client_api::{AuxStore, Backend, BlockBackend, BlockchainEvents, Finalizer, HeaderBackend};
use serde::Serialize;
use sp_api::ProvideRuntimeApi;
use sp_blockchain::HeaderMetadata;
use sp_core::H256;
use sp_runtime::traits::{Block as BlockT, Header as HeaderT};
use sp_silt_consensus::{SILT_FINALITY_ENGINE_ID, SeatId, SetId, SiltConsensusApi};
use std::sync::Arc;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RoundState {
    pub set_id: SetId,
    pub round: u64,
    pub threshold: u32,
    pub committee_size: u32,
    pub prevotes: u32,
    pub precommits: u32,
    pub finalized_number: Number,
    pub finalized_hash: H256,
    pub rounds_completed: u64,
    pub gossip_bytes: Vec<(String, String, u64)>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CommitteeMember {
    pub seat: SeatId,
    pub key_gen: u16,
    pub key_hash: H256,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalSeat {
    pub seat: SeatId,
    pub key_gen: u16,
    pub key_hash: H256,
    pub state: String,
    pub last_check_in_window: Option<u32>,
    pub doppelganger_blocked: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SlotLeader {
    pub slot: u64,
    pub seat: SeatId,
    pub key_gen: u16,
    pub key_hash: H256,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Proof {
    pub block_number: Number,
    pub block_hash: H256,
    /// Hex SCALE `FinalityCertificate`.
    pub certificate: String,
}

#[rpc(server)]
pub trait SiltConsensusRpc {
    #[method(name = "siltConsensus_roundState")]
    fn round_state(&self) -> RpcResult<Option<RoundState>>;
    #[method(name = "siltConsensus_committee")]
    fn committee(&self, set_id: Option<SetId>) -> RpcResult<Option<Vec<CommitteeMember>>>;
    /// A certificate proving block `number` (or a later block on the same chain) final.
    #[method(name = "siltConsensus_proveFinality")]
    fn prove_finality(&self, number: Number) -> RpcResult<Option<Proof>>;
    #[method(name = "siltConsensus_slotLeader")]
    fn slot_leader(&self, slot: Option<u64>) -> RpcResult<Option<SlotLeader>>;
    #[method(name = "siltConsensus_localSeats")]
    fn local_seats(&self) -> RpcResult<Vec<LocalSeat>>;
    #[subscription(name = "siltConsensus_subscribeJustifications" => "siltConsensus_justification", unsubscribe = "siltConsensus_unsubscribeJustifications", item = Proof)]
    async fn subscribe_justifications(&self) -> SubscriptionResult;
}

pub struct SiltConsensusRpcImpl<B: BlockT, BE, C> {
    chain: Arc<ClientChain<B, BE, C>>,
    shared: Arc<Shared>,
    keystore: Arc<SeatKeystore>,
}

impl<B: BlockT, BE, C> SiltConsensusRpcImpl<B, BE, C> {
    pub fn new(chain: Arc<ClientChain<B, BE, C>>, shared: Arc<Shared>, keystore: Arc<SeatKeystore>) -> Self {
        Self { chain, shared, keystore }
    }
}

fn err(e: impl std::fmt::Display) -> ErrorObjectOwned {
    ErrorObjectOwned::owned(1, e.to_string(), None::<()>)
}

#[async_trait]
impl<B, BE, C> SiltConsensusRpcServer for SiltConsensusRpcImpl<B, BE, C>
where
    B: BlockT<Hash = H256>,
    B::Header: HeaderT<Number = Number>,
    BE: Backend<B> + 'static,
    C: HeaderBackend<B>
        + HeaderMetadata<B, Error = sp_blockchain::Error>
        + Finalizer<B, BE>
        + AuxStore
        + BlockBackend<B>
        + BlockchainEvents<B>
        + ProvideRuntimeApi<B>
        + Send
        + Sync
        + 'static,
    C::Api: SiltConsensusApi<B>,
{
    fn round_state(&self) -> RpcResult<Option<RoundState>> {
        let st = self.shared.state.lock();
        let Some((set_id, round)) = st.current else { return Ok(None) };
        let (pv, pc) = st.round_votes.get(&(set_id, round)).map(|(a, b)| (a.len(), b.len())).unwrap_or_default();
        drop(st);
        let info = self.chain.client.info();
        let members = self
            .chain
            .client
            .runtime_api()
            .committee(info.finalized_hash, set_id)
            .map_err(err)?
            .unwrap_or_default();
        let k = members.len() as u32;
        Ok(Some(RoundState {
            set_id,
            round,
            threshold: sp_silt_consensus::threshold(k),
            committee_size: k,
            prevotes: pv as u32,
            precommits: pc as u32,
            finalized_number: info.finalized_number,
            finalized_hash: info.finalized_hash,
            rounds_completed: self.shared.metrics.rounds(),
            gossip_bytes: self
                .shared
                .metrics
                .totals()
                .into_iter()
                .map(|((d, k), v)| (d.to_string(), k.to_string(), v))
                .collect(),
        }))
    }

    fn committee(&self, set_id: Option<SetId>) -> RpcResult<Option<Vec<CommitteeMember>>> {
        let client = &self.chain.client;
        let best = client.info().best_hash;
        let api = client.runtime_api();
        let set_id = match set_id {
            Some(s) => s,
            None => api.finality_state(best).map_err(err)?.current_set_id,
        };
        Ok(api.committee(best, set_id).map_err(err)?.map(|m| {
            m.into_iter()
                .map(|(seat, key_gen, key)| CommitteeMember { seat, key_gen, key_hash: key.key_hash() })
                .collect()
        }))
    }

    fn prove_finality(&self, number: Number) -> RpcResult<Option<Proof>> {
        let client = &self.chain.client;
        let info = client.info();
        if number > info.finalized_number {
            return Ok(None);
        }
        // Stored justifications sit at least once per epoch; scan forward to the next one.
        let mut n = number;
        while n <= info.finalized_number && n.saturating_sub(number) < 50_000 {
            if let Some(hash) = client.hash(n).map_err(err)? {
                if let Some(j) = client.justifications(hash).map_err(err)?.and_then(|j| j.into_justification(SILT_FINALITY_ENGINE_ID)) {
                    return Ok(Some(Proof { block_number: n, block_hash: hash, certificate: format!("0x{}", hex::encode(j)) }));
                }
            }
            n += 1;
        }
        Ok(self.chain.load_latest().filter(|c| c.target_number >= number).map(|c| Proof {
            block_number: c.target_number,
            block_hash: c.target_hash,
            certificate: format!("0x{}", hex::encode(c.encode())),
        }))
    }

    fn slot_leader(&self, slot: Option<u64>) -> RpcResult<Option<SlotLeader>> {
        let client = &self.chain.client;
        let best = client.info().best_hash;
        let api = client.runtime_api();
        let slot = match slot {
            Some(s) => s,
            None => api.clock(best).map_err(err)?.current_slot.saturating_add(1),
        };
        Ok(api.slot_leader(best, slot).map_err(err)?.map(|(seat, key_gen, key)| SlotLeader {
            slot,
            seat,
            key_gen,
            key_hash: key.key_hash(),
        }))
    }

    fn local_seats(&self) -> RpcResult<Vec<LocalSeat>> {
        let client = &self.chain.client;
        let best = client.info().best_hash;
        let keys = self.keystore.key_hashes();
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let found = client.runtime_api().seats_for_keys(best, keys).map_err(err)?;
        Ok(found
            .into_iter()
            .map(|(kh, i)| LocalSeat {
                seat: i.seat,
                key_gen: i.key_gen,
                key_hash: kh,
                state: format!("{:?}", i.state),
                last_check_in_window: i.last_check_in_window,
                doppelganger_blocked: self.shared.doppelganger.is_disabled(i.seat),
            })
            .collect())
    }

    async fn subscribe_justifications(&self, pending: PendingSubscriptionSink) -> SubscriptionResult {
        let sink = pending.accept().await?;
        let mut finality = self.chain.client.finality_notification_stream();
        while let Some(n) = finality.next().await {
            let Some(cert) = self.chain.load_latest() else { continue };
            if cert.target_hash != n.hash {
                continue;
            }
            let proof = Proof {
                block_number: cert.target_number,
                block_hash: cert.target_hash,
                certificate: format!("0x{}", hex::encode(cert.encode())),
            };
            let msg = SubscriptionMessage::from_json(&proof)?;
            if sink.send(msg).await.is_err() {
                break;
            }
        }
        Ok(())
    }
}
