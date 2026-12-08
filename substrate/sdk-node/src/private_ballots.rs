//! Pull signed ballot batches from a paired private SDK node over its native connection.
//! The disposable signer validates every envelope against the slot and candidate.
use crate::Block;
use sc_network::{
    request_responses::{IncomingRequest, OutgoingResponse},
    service::traits::NetworkService,
    IfDisconnected, Litep2pNetworkBackend, NetworkBackend, PeerId, ProtocolName,
};
use sp_core::{Bytes, H256};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const MAX_BATCH: usize = 1024 * 1024;
const MAX_SLOT_BYTES: usize = 64 * MAX_BATCH;

#[derive(Default)]
struct Slot {
    peer: Option<PeerId>,
    candidate: Option<H256>,
    batches: Vec<Vec<u8>>,
    bytes: usize,
}

#[derive(Clone)]
pub(crate) struct Ballots {
    feeds: Arc<Mutex<std::collections::VecDeque<(H256, Vec<Vec<u8>>, usize)>>>,
    slot: Arc<Mutex<Slot>>,
    name: ProtocolName,
    network: Arc<dyn NetworkService>,
}

pub(crate) fn protocol(
    net: &mut sc_network::config::FullNetworkConfiguration<Block, H256, Litep2pNetworkBackend>,
    genesis: H256,
) -> (ProtocolName, async_channel::Receiver<IncomingRequest>) {
    let name: ProtocolName = format!("/{genesis:x}/silt/private-bonded-ballots/1").into();
    let (tx, rx) = async_channel::bounded(8);
    net.add_request_response_protocol(
        <Litep2pNetworkBackend as NetworkBackend<Block, H256>>::request_response_config(
            name.clone(),
            vec![],
            37,
            MAX_BATCH as u64 + 1,
            Duration::from_secs(4),
            Some(tx),
        ),
    );
    (name, rx)
}

impl Ballots {
    pub(crate) fn start(
        tasks: &sc_service::TaskManager,
        name: ProtocolName,
        rx: async_channel::Receiver<IncomingRequest>,
        network: Arc<dyn NetworkService>,
    ) -> Self {
        let state = Self {
            feeds: Default::default(),
            slot: Default::default(),
            name,
            network,
        };
        let slot = state.slot.clone();
        let feeds = state.feeds.clone();
        tasks
            .spawn_handle()
            .spawn("private-bonded-ballots", None, async move {
                while let Ok(req) = rx.recv().await {
                    // A read-only feed of the local validator's messages. A
                    // network request can never append a ballot or select a parent.
                    if req.payload.len() == 37 && req.payload[0] == 1 {
                        let parent = H256::from_slice(&req.payload[1..33]);
                        let index = u32::from_le_bytes(req.payload[33..].try_into().unwrap()) as usize;
                        let logs = feeds.lock().expect("validator feed lock");
                        let mut reply = vec![0];
                        if let Some(row) = logs.iter().find(|row| row.0 == parent).and_then(|row| row.1.get(index)) {
                            reply[0] = 1;
                            reply.extend_from_slice(row);
                        }
                        let _ = req.pending_response.send(OutgoingResponse { result: Ok(reply), reputation_changes: vec![], sent_feedback: None });
                        continue;
                    }
                    let s = slot.lock().expect("private ballot log lock");
                    let result = match req.payload.as_slice().split_at_checked(32) {
                        Some((hash, cursor))
                            if cursor.len() == 4
                                && s.peer == Some(req.peer)
                                && s.candidate.as_ref().is_some_and(|v| v.as_bytes() == hash) =>
                        {
                            let idx = u32::from_le_bytes(cursor.try_into().unwrap()) as usize;
                            if let Some(batch) = s.batches.get(idx) {
                                let mut response = Vec::with_capacity(1 + batch.len());
                                response.push(1);
                                response.extend_from_slice(batch);
                                Ok(response)
                            } else if idx == s.batches.len() {
                                Ok(vec![0])
                            } else {
                                Err(())
                            }
                        }
                        _ => Err(()),
                    };
                    let _ = req.pending_response.send(OutgoingResponse {
                        result,
                        reputation_changes: vec![],
                        sent_feedback: None,
                    });
                }
            });
        state
    }

    pub(crate) fn register(
        &self,
        rpc: &mut jsonrpsee::RpcModule<()>,
    ) -> Result<(), sc_service::Error> {
        type Error = jsonrpsee::types::ErrorObjectOwned;
        let error = |s: &str| Error::owned(-32000, s.to_owned(), None::<()>);
        let registration =
            |e: jsonrpsee::core::RegisterMethodError| sc_service::Error::Other(e.to_string());
        let feeds = self.feeds.clone();
        rpc.register_method("silt_validatorPublish", move |params, _, _| -> Result<u32, Error> {
            let (parent, data): (H256, Bytes) = params.parse()?;
            if data.is_empty() || data.len() > MAX_BATCH { return Err(error("invalid validator message size")); }
            let mut logs = feeds.lock().map_err(|_| error("validator feed lock"))?;
            if !logs.iter().any(|row| row.0 == parent) {
                if logs.len() >= 3 { logs.pop_front(); }
                logs.push_back((parent, Vec::new(), 0));
            }
            let row = logs.iter_mut().find(|row| row.0 == parent).unwrap();
            if row.1.len() >= 8192 || row.2 + data.len() > MAX_SLOT_BYTES {return Err(error("validator feed full"));}
            row.2 += data.len();
            row.1.push(data.0);
            Ok(row.1.len() as u32 - 1)
        }).map_err(registration)?;
        let state = self.clone();
        rpc.register_async_method("silt_validatorRead", move |params, _, _| {
            let state = state.clone();
            async move {
                let (peer, parent, index): (String,H256,u32) = params.parse()?;
                let mut query = vec![1];
                query.extend_from_slice(parent.as_bytes());
                query.extend_from_slice(&index.to_le_bytes());
                let (data,_) = state.network.request(peer.parse().map_err(|_| error("invalid peer"))?,
                    state.name.clone(), query, None, IfDisconnected::ImmediateError).await
                    .map_err(|_| error("validator peer unavailable"))?;
                match data.split_first() {
                    Some((0,[])) => Ok(None),
                    Some((1,raw)) => Ok(Some(Bytes(raw.to_vec()))),
                    _ => Err(error("malformed validator feed response")),
                }
            }
        }).map_err(registration)?;
        let state = self.clone();
        rpc.register_method(
            "silt_privateBallotOpen",
            move |params, _, _| -> Result<(), Error> {
                let (peer, candidate): (String, H256) = params.parse()?;
                let peer = peer.parse::<PeerId>().map_err(|_| error("invalid peer"))?;
                let mut s = state.slot.lock().unwrap();
                if s.peer.is_some_and(|old| old != peer) {
                    return Err(error("paired peer changed"));
                }
                if s.candidate != Some(candidate) {
                    *s = Slot {
                        peer: Some(peer),
                        candidate: Some(candidate),
                        ..Default::default()
                    };
                }
                Ok(())
            },
        )
        .map_err(registration)?;
        let state = self.clone();
        rpc.register_method(
            "silt_privateBallotAppend",
            move |params, _, _| -> Result<(), Error> {
                let (candidate, idx, bytes): (H256, u32, Bytes) = params.parse()?;
                let mut s = state.slot.lock().unwrap();
                if s.candidate != Some(candidate) || bytes.is_empty() || bytes.len() > MAX_BATCH {
                    return Err(error("invalid batch"));
                }
                if let Some(old) = s.batches.get(idx as usize) {
                    return if *old == bytes.0 {
                        Ok(())
                    } else {
                        Err(error("conflicting batch"))
                    };
                }
                if s.batches.len() != idx as usize
                    || idx >= 8192
                    || s.bytes + bytes.len() > MAX_SLOT_BYTES
                {
                    return Err(error("private slot log limit or cursor mismatch"));
                }
                s.bytes += bytes.len();
                s.batches.push(bytes.0);
                Ok(())
            },
        )
        .map_err(registration)?;
        let state = self.clone();
        rpc.register_async_method("silt_privateBallotPull", move |params, _, _| {
            let state = state.clone();
            async move {
                let (candidate, idx): (H256, u32) = params.parse()?;
                let peer = {
                    let s = state.slot.lock().unwrap();
                    if s.candidate != Some(candidate) {
                        return Err(error("wrong private slot"));
                    }
                    s.peer.ok_or_else(|| error("no paired peer"))?
                };
                let mut query = candidate.as_bytes().to_vec();
                query.extend_from_slice(&idx.to_le_bytes());
                let (bytes, _) = state
                    .network
                    .request(
                        peer,
                        state.name.clone(),
                        query,
                        None,
                        IfDisconnected::ImmediateError,
                    )
                    .await
                    .map_err(|_| error("private ballot peer unavailable"))?;
                match bytes.split_first() {
                    Some((0, [])) => Ok(None),
                    Some((1, data)) if !data.is_empty() => Ok(Some(Bytes(data.to_vec()))),
                    _ => Err(error("invalid ballot reply")),
                }
            }
        })
        .map_err(registration)?;
        Ok(())
    }
}
