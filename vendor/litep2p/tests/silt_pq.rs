// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! Silt N1 against an independent Noise implementation (rust-libp2p 0.51), and full
//! `Litep2p` instances (silt/PQNET-N1.md).
//!
//! rust-libp2p stands in for an "old" node that has never heard of `/silt/pq-tls/1` or the
//! Noise PQ-capable flag: it must answer "na" to the PQ offer and skip the unknown protobuf
//! field.

use futures::{Stream, StreamExt};
use libp2p::{
    identity, ping,
    swarm::{keep_alive, NetworkBehaviour, SwarmBuilder, SwarmEvent},
    Swarm,
};
use litep2p::{
    config::ConfigBuilder,
    crypto::ed25519::Keypair,
    protocol::libp2p::ping::{Config as PingConfig, PingEvent},
    silt_pq::{PqConfig, PqMode, PqStats, Refusal},
    transport::tcp::config::Config as TcpConfig,
    Litep2p, Litep2pEvent,
};
use multiaddr::{Multiaddr, Protocol};

use std::{sync::Arc, time::Duration};

const GENESIS: [u8; 32] = [0x51; 32];

#[derive(NetworkBehaviour, Default)]
struct Behaviour {
    keep_alive: keep_alive::Behaviour,
    ping: ping::Behaviour,
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
}

fn litep2p(
    mode: Option<PqMode>,
) -> (Litep2p, Box<dyn Stream<Item = PingEvent> + Send + Unpin>, Arc<PqStats>) {
    let (ping_config, ping_events) = PingConfig::default();
    let pq = mode.map(|mode| PqConfig::new(mode, GENESIS, None));
    let stats = pq.as_ref().map(|c| Arc::clone(&c.stats)).unwrap_or_default();
    let litep2p = Litep2p::new(
        ConfigBuilder::new()
            .with_keypair(Keypair::generate())
            .with_tcp(TcpConfig {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
                silt_pq: pq.map(Arc::new),
                ..Default::default()
            })
            .with_libp2p_ping(ping_config)
            .build(),
    )
    .unwrap();
    (litep2p, ping_events, stats)
}

fn libp2p() -> Swarm<Behaviour> {
    let key = identity::Keypair::generate_ed25519();
    let peer = libp2p::PeerId::from(key.public());
    let transport = libp2p::tokio_development_transport(key).unwrap();
    let mut swarm = SwarmBuilder::with_tokio_executor(transport, Behaviour::default(), peer).build();
    swarm.listen_on("/ip4/127.0.0.1/tcp/0".parse().unwrap()).unwrap();
    swarm
}

/// Wait until both sides saw a ping (`expect_ok`) or until 6 s pass without one.
async fn ping_exchange(
    mut swarm: Swarm<Behaviour>,
    mut ping_events: Box<dyn Stream<Item = PingEvent> + Send + Unpin>,
    expect_ok: bool,
) {
    let (mut libp2p_done, mut litep2p_done) = (false, false);
    let deadline = tokio::time::sleep(Duration::from_secs(6));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            event = swarm.select_next_some() => {
                if let SwarmEvent::Behaviour(BehaviourEvent::Ping(ping::Event { result: Ok(_), .. })) = event {
                    libp2p_done = true;
                }
            }
            _ = ping_events.next() => litep2p_done = true,
            _ = &mut deadline => {
                assert!(!expect_ok, "no ping in time (libp2p {libp2p_done}, litep2p {litep2p_done})");
                return;
            }
        }
        if libp2p_done && litep2p_done {
            assert!(expect_ok, "ping worked but the link should have been refused");
            return;
        }
    }
}

async fn libp2p_listen_address(swarm: &mut Swarm<Behaviour>) -> Multiaddr {
    loop {
        if let SwarmEvent::NewListenAddr { address, .. } = swarm.select_next_some().await {
            return address.to_string().parse().unwrap();
        }
    }
}

#[tokio::test]
async fn old_libp2p_dials_hybrid_n1() {
    init_tracing();
    let mut swarm = libp2p();
    let (mut litep2p, pings, stats) = litep2p(Some(PqMode::Hybrid));
    let address = litep2p.listen_addresses().next().unwrap().clone();
    swarm.dial(address.to_string().parse::<libp2p::Multiaddr>().unwrap()).unwrap();
    tokio::spawn(async move { while litep2p.next_event().await.is_some() {} });
    ping_exchange(swarm, pings, true).await;
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.opened_noise, 1);
    assert_eq!(snapshot.opened_pq, 0);
}

#[tokio::test]
async fn hybrid_n1_dials_old_libp2p() {
    init_tracing();
    let mut swarm = libp2p();
    let address = libp2p_listen_address(&mut swarm).await;
    let peer = *swarm.local_peer_id();
    let address = address.with(Protocol::P2p(
        multihash::Multihash::from_bytes(&peer.to_bytes()).unwrap(),
    ));
    let (mut litep2p, pings, stats) = litep2p(Some(PqMode::Hybrid));
    litep2p.dial_address(address).await.unwrap();
    tokio::spawn(async move { while litep2p.next_event().await.is_some() {} });
    ping_exchange(swarm, pings, true).await;
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.opened_noise, 1);
    for (label, count) in snapshot.refusals {
        assert_eq!(count, 0, "{label}");
    }
}

#[tokio::test]
async fn pq_only_n1_and_old_libp2p_never_connect() {
    init_tracing();
    // old dials pq-only
    let mut swarm = libp2p();
    let (mut litep2p_node, pings, stats) = litep2p(Some(PqMode::PqOnly));
    let address = litep2p_node.listen_addresses().next().unwrap().clone();
    swarm.dial(address.to_string().parse::<libp2p::Multiaddr>().unwrap()).unwrap();
    tokio::spawn(async move { while litep2p_node.next_event().await.is_some() {} });
    ping_exchange(swarm, pings, false).await;
    assert_eq!(stats.snapshot().opened_noise, 0);
    assert!(stats.refusals(Refusal::PeerNotPqCapable) >= 1);

    // pq-only dials old
    let mut swarm = libp2p();
    let address = libp2p_listen_address(&mut swarm).await;
    let peer = *swarm.local_peer_id();
    let address = address.with(Protocol::P2p(
        multihash::Multihash::from_bytes(&peer.to_bytes()).unwrap(),
    ));
    let (mut litep2p_node, pings, stats) = litep2p(Some(PqMode::PqOnly));
    litep2p_node.dial_address(address).await.unwrap();
    tokio::spawn(async move { while litep2p_node.next_event().await.is_some() {} });
    ping_exchange(swarm, pings, false).await;
    assert_eq!(stats.snapshot().opened_noise, 0);
    assert!(stats.refusals(Refusal::PeerNotPqCapable) >= 1);
}

#[tokio::test]
async fn two_n1_nodes_ping_over_pq_tls() {
    init_tracing();
    let (mut a, mut a_pings, a_stats) = litep2p(Some(PqMode::Hybrid));
    let (mut b, _b_pings, b_stats) = litep2p(Some(PqMode::PqOnly));
    let address = b.listen_addresses().next().unwrap().clone();
    a.dial_address(address).await.unwrap();
    tokio::spawn(async move { while b.next_event().await.is_some() {} });
    let mut established = false;
    let deadline = tokio::time::sleep(Duration::from_secs(6));
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            event = a.next_event() => {
                if let Some(Litep2pEvent::ConnectionEstablished { .. }) = event { established = true; }
            }
            _ = a_pings.next() => break,
            _ = &mut deadline => panic!("no ping over PQ-TLS"),
        }
    }
    assert!(established);
    assert_eq!(a_stats.snapshot().opened_pq, 1);
    assert_eq!(b_stats.snapshot().opened_pq, 1);
    assert_eq!(a_stats.snapshot().peers.len(), 1);
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_listen_address_is_refused_with_pq() {
    init_tracing();
    let result = Litep2p::new(
        ConfigBuilder::new()
            .with_keypair(Keypair::generate())
            .with_tcp(TcpConfig {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
                silt_pq: Some(Arc::new(PqConfig::new(PqMode::Hybrid, GENESIS, None))),
                ..Default::default()
            })
            .with_websocket(litep2p::transport::websocket::config::Config {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0/ws".parse().unwrap()],
                ..Default::default()
            })
            .build(),
    );
    assert!(result.is_err());
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_peer_addresses_are_skipped_not_banned() {
    init_tracing();
    // sc-network always passes a WebSocket config (empty listen list): it is dropped.
    let mut node = Litep2p::new(
        ConfigBuilder::new()
            .with_keypair(Keypair::generate())
            .with_tcp(TcpConfig {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
                silt_pq: Some(Arc::new(PqConfig::new(PqMode::Hybrid, GENESIS, None))),
                ..Default::default()
            })
            .with_websocket(litep2p::transport::websocket::config::Config {
                listen_addresses: Vec::new(),
                ..Default::default()
            })
            .build(),
    )
    .unwrap();
    let peer = litep2p::PeerId::random();
    let hash = multihash::Multihash::from_bytes(&peer.to_bytes()).unwrap();
    let ws: Multiaddr = "/ip4/127.0.0.1/tcp/9/ws".parse().unwrap();
    let tcp: Multiaddr = "/ip4/127.0.0.1/tcp/9".parse().unwrap();
    // the /ws address is ignored; the peer's TCP address is still accepted
    assert_eq!(node.add_known_address(peer, std::iter::once(ws.with(Protocol::P2p(hash)))), 0);
    assert_eq!(node.add_known_address(peer, std::iter::once(tcp.with(Protocol::P2p(hash)))), 1);
    let _ = &mut node;
}
