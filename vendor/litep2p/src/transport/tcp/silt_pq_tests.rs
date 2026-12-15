// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! Silt N1 link tests: old (Noise-only) and N1 nodes in every combination, downgrade
//! attempts, pins, genesis, handshake limits and clock skew (silt/PQNET-N1.md).

use super::{
    connection::{NegotiatedConnection, TcpConnection},
    *,
};
use crate::{
    codec::ProtocolCodec,
    crypto::{
        ed25519::Keypair,
        noise::{MAX_READ_AHEAD_FACTOR, MAX_WRITE_BUFFER_SIZE},
        PublicKey,
    },
    error::NegotiationError,
    executor::DefaultExecutor,
    multistream_select::{dialer_select_proto, listener_select_proto, Version},
    silt_pq::{
        build_certificate_with_binding, key_from_seed, LinkKind, PqConfig, PqMode, PqState,
        PqStats, Refusal, NOISE_PROTOCOL, PQ_PROTOCOL,
    },
    transport::{common::listener::AddressType, manager::ProtocolContext},
    types::protocol::ProtocolName,
    BandwidthSink, PeerId,
};

use openssl::ssl::{Ssl, SslContextBuilder, SslMethod, SslVerifyMode, SslVersion};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc::channel,
};
use tokio_util::compat::TokioAsyncReadCompatExt;

use std::{
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use std::collections::HashSet;

const GENESIS: [u8; 32] = [0x51; 32];
const OTHER_GENESIS: [u8; 32] = [0x52; 32];
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const STEP_TIMEOUT: Duration = Duration::from_secs(3);

static NEXT_CONNECTION: AtomicUsize = AtomicUsize::new(1);

fn connection_id() -> ConnectionId {
    ConnectionId::from(NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed))
}

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

/// A test node: Ed25519 identity plus optional N1 state ("old" when `pq` is `None`).
struct Node {
    keypair: Keypair,
    pq: Option<Arc<PqState>>,
    stats: Arc<PqStats>,
}

impl Node {
    fn old() -> Self {
        Self {
            keypair: Keypair::generate(),
            pq: None,
            stats: Arc::new(PqStats::default()),
        }
    }

    fn n1(mode: PqMode) -> Self {
        Self::with(|_| PqConfig::new(mode, GENESIS, None))
    }

    fn with(make: impl FnOnce(&Keypair) -> PqConfig) -> Self {
        let keypair = Keypair::generate();
        let config = make(&keypair);
        Self::from_config(keypair, config, now())
    }

    fn from_config(keypair: Keypair, config: PqConfig, now_unix: i64) -> Self {
        Self::build(keypair, config, now_unix, None)
    }

    /// N1 node with custom strip timers (redial interval, hint hold).
    fn n1_with_timers(retry_interval: Duration, hint_hold: Duration) -> Self {
        Self::build(
            Keypair::generate(),
            PqConfig::new(PqMode::Hybrid, GENESIS, None),
            now(),
            Some((retry_interval, hint_hold)),
        )
    }

    fn build(
        keypair: Keypair,
        config: PqConfig,
        now_unix: i64,
        timers: Option<(Duration, Duration)>,
    ) -> Self {
        let stats = Arc::clone(&config.stats);
        let mut pq = PqState::new_at(Arc::new(config), &keypair, now_unix).unwrap();
        if let Some((retry, hold)) = timers {
            pq.set_strip_timers(retry, hold);
        }
        Self {
            keypair,
            pq: Some(Arc::new(pq)),
            stats,
        }
    }

    fn peer(&self) -> PeerId {
        PeerId::from_public_key(&PublicKey::Ed25519(self.keypair.public()))
    }

    fn pin(&self) -> [u8; 32] {
        self.pq.as_ref().unwrap().local_pin()
    }

    fn refusals(&self, reason: Refusal) -> u64 {
        self.stats.refusals(reason)
    }
}

type LinkResult = Result<NegotiatedConnection, NegotiationError>;

async fn dial(node: &Node, stream: TcpStream, peer: Option<PeerId>, id: ConnectionId) -> LinkResult {
    let address = stream.peer_addr().unwrap();
    TcpConnection::open_connection_with_pq(
        id,
        node.keypair.clone(),
        stream,
        AddressType::Socket(address),
        peer,
        Default::default(),
        MAX_READ_AHEAD_FACTOR,
        MAX_WRITE_BUFFER_SIZE,
        OPEN_TIMEOUT,
        STEP_TIMEOUT,
        node.pq.clone(),
    )
    .await
}

async fn accept(node: &Node, stream: TcpStream, timeout: Duration) -> LinkResult {
    let address = stream.peer_addr().unwrap();
    TcpConnection::accept_connection_with_pq(
        stream,
        connection_id(),
        node.keypair.clone(),
        address,
        Default::default(),
        MAX_READ_AHEAD_FACTOR,
        MAX_WRITE_BUFFER_SIZE,
        timeout,
        STEP_TIMEOUT,
        node.pq.clone(),
    )
    .await
}

/// Dial `listener` from `dialer` over loopback, naming `dial_peer` in the address.
async fn link_as(dialer: &Node, listener: &Node, dial_peer: Option<PeerId>) -> (LinkResult, LinkResult) {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    tokio::join!(
        async {
            let stream = TcpStream::connect(address).await.unwrap();
            dial(dialer, stream, dial_peer, connection_id()).await
        },
        async {
            let (stream, _) = tcp.accept().await.unwrap();
            accept(listener, stream, OPEN_TIMEOUT).await
        }
    )
}

async fn link(dialer: &Node, listener: &Node) -> (LinkResult, LinkResult) {
    link_as(dialer, listener, Some(listener.peer())).await
}

fn assert_link(result: &LinkResult, kind: LinkKind, peer: PeerId) {
    match result {
        Ok(connection) => {
            assert_eq!(connection.link(), kind);
            assert_eq!(connection.peer(), peer);
        }
        Err(error) => panic!("expected a {kind:?} link, got {error:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// old <-> N1 in both directions
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn old_to_old_uses_noise() {
    init_tracing();
    let (a, b) = (Node::old(), Node::old());
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Noise, b.peer());
    assert_link(&l, LinkKind::Noise, a.peer());
}

#[tokio::test]
async fn n1_dials_old_over_noise() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::old());
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Noise, b.peer());
    assert_link(&l, LinkKind::Noise, a.peer());
    for reason in Refusal::ALL {
        assert_eq!(a.refusals(reason), 0, "{reason:?}");
    }
}

#[tokio::test]
async fn old_dials_n1_over_noise() {
    init_tracing();
    let (a, b) = (Node::old(), Node::n1(PqMode::Hybrid));
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Noise, b.peer());
    assert_link(&l, LinkKind::Noise, a.peer());
    for reason in Refusal::ALL {
        assert_eq!(b.refusals(reason), 0, "{reason:?}");
    }
}

#[tokio::test]
async fn n1_to_n1_uses_pq_tls() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::n1(PqMode::Hybrid));
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
}

#[tokio::test]
async fn n1_without_peer_id_in_address_uses_pq_tls() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::n1(PqMode::Hybrid));
    let (d, l) = link_as(&a, &b, None).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
}

#[tokio::test]
async fn pq_only_listener_accepts_hybrid_dialer() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::n1(PqMode::PqOnly));
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
}

#[tokio::test]
async fn dialed_peer_id_mismatch_over_pq_is_refused() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::n1(PqMode::Hybrid));
    let wrong = PeerId::random();
    let (d, _) = link_as(&a, &b, Some(wrong)).await;
    match d {
        Err(NegotiationError::PeerIdMismatch(dialed, got)) => {
            assert_eq!(dialed, wrong);
            assert_eq!(got, b.peer());
        }
        other => panic!("expected PeerIdMismatch, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// pq-only refuses Noise both ways
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn pq_only_dialer_refuses_noise() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::PqOnly), Node::old());
    let (d, l) = link(&a, &b).await;
    assert!(d.is_err() && l.is_err(), "{d:?} {l:?}");
    assert_eq!(a.refusals(Refusal::PeerNotPqCapable), 1);
}

#[tokio::test]
async fn pq_only_listener_refuses_noise() {
    init_tracing();
    let (a, b) = (Node::old(), Node::n1(PqMode::PqOnly));
    let (d, l) = link(&a, &b).await;
    assert!(d.is_err() && l.is_err(), "{d:?} {l:?}");
    assert_eq!(b.refusals(Refusal::PeerNotPqCapable), 1);
}

#[tokio::test]
async fn pq_only_and_hybrid_use_pq_tls() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::PqOnly), Node::n1(PqMode::Hybrid));
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
    let (d, l) = link(&b, &a).await;
    assert_link(&d, LinkKind::Pq, a.peer());
    assert_link(&l, LinkKind::Pq, b.peer());
}

// ---------------------------------------------------------------------------------------------
// pins
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn pinned_peer_with_right_pin_connects() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let (b_peer, b_pin) = (b.peer(), b.pin());
    let a = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(b_peer, b_pin).unwrap();
        config
    });
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
}

#[tokio::test]
async fn wrong_pin_refused_by_dialer() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let b_peer = b.peer();
    let a = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(b_peer, [0xee; 32]).unwrap();
        config
    });
    let (d, _) = link(&a, &b).await;
    assert!(d.is_err());
    assert_eq!(a.refusals(Refusal::PinMismatch), 1);
}

#[tokio::test]
async fn wrong_pin_refused_by_listener_for_inbound() {
    init_tracing();
    // The listener pins the *dialer's* PeerId: pins apply to inbound links too.
    let a = Node::n1(PqMode::Hybrid);
    let a_peer = a.peer();
    let b = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(a_peer, [0xee; 32]).unwrap();
        config
    });
    let (_, l) = link(&a, &b).await;
    assert!(l.is_err());
    assert_eq!(b.refusals(Refusal::PinMismatch), 1);
}

#[tokio::test]
async fn second_pin_allows_key_rotation() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let (b_peer, b_pin) = (b.peer(), b.pin());
    let a = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(b_peer, [0x01; 32]).unwrap();
        config.add_pin(b_peer, b_pin).unwrap();
        config
    });
    let (d, _) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
}

#[tokio::test]
async fn pinned_peer_never_falls_back_to_noise() {
    init_tracing();
    // Dialer side: the pinned peer only speaks Noise (old or attacker), so nothing connects.
    let b = Node::old();
    let b_peer = b.peer();
    let a = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(b_peer, [0x01; 32]).unwrap();
        config
    });
    for _ in 0..3 {
        // repeated dials (the reconnect path) stay PQ-only
        let (d, l) = link(&a, &b).await;
        assert!(d.is_err() && l.is_err(), "{d:?} {l:?}");
    }
    assert_eq!(a.refusals(Refusal::PeerNotPqCapable), 3);

    // Listener side: an inbound Noise link from a pinned PeerId is refused.
    let c = Node::old();
    let c_peer = c.peer();
    let d_node = Node::with(|_| {
        let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
        config.add_pin(c_peer, [0x01; 32]).unwrap();
        config
    });
    let (_, l) = link(&c, &d_node).await;
    assert!(l.is_err());
    assert_eq!(d_node.refusals(Refusal::PeerNotPqCapable), 1);
}

// ---------------------------------------------------------------------------------------------
// genesis
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn wrong_genesis_refused_both_ways() {
    init_tracing();
    let a = Node::n1(PqMode::Hybrid);
    let b = Node::with(|_| PqConfig::new(PqMode::Hybrid, OTHER_GENESIS, None));
    let (d, l) = link(&a, &b).await;
    assert!(d.is_err() && l.is_err(), "{d:?} {l:?}");
    // Each side refuses the other's binding (whichever finishes first may see a reset instead).
    assert!(a.refusals(Refusal::WrongGenesis) + b.refusals(Refusal::WrongGenesis) >= 1);
}

// ---------------------------------------------------------------------------------------------
// stripped PQ offer
// ---------------------------------------------------------------------------------------------

/// An on-path attacker that answers "na" to `/silt/pq-tls/1` for the first `strip` connections
/// (forcing `/noise` with the real listener) and relays later connections untouched.
async fn stripping_proxy(upstream: SocketAddr, strip: usize) -> SocketAddr {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    tokio::spawn(async move {
        let mut count = 0usize;
        loop {
            let Ok((mut down, _)) = tcp.accept().await else { return };
            count += 1;
            let stripping = count <= strip;
            tokio::spawn(async move {
                if stripping {
                    let Ok((_, down)) =
                        listener_select_proto(TokioAsyncReadCompatExt::compat(down), vec![NOISE_PROTOCOL]).await
                    else {
                        return;
                    };
                    let up = TcpStream::connect(upstream).await.unwrap();
                    let Ok((_, up)) = dialer_select_proto(
                        TokioAsyncReadCompatExt::compat(up),
                        vec![NOISE_PROTOCOL],
                        Version::V1,
                    )
                    .await
                    else {
                        return;
                    };
                    let mut down = down.inner().into_inner();
                    let mut up = up.inner().into_inner();
                    let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                } else {
                    let mut up = TcpStream::connect(upstream).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut down, &mut up).await;
                }
            });
        }
    });
    address
}

#[tokio::test]
async fn stripped_offer_detected_by_both_ends() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::Hybrid), Node::n1(PqMode::Hybrid));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = stripping_proxy(tcp.local_addr().unwrap(), usize::MAX).await;
    let id = connection_id();
    let (d, l) = tokio::join!(
        async {
            let stream = TcpStream::connect(proxy).await.unwrap();
            dial(&a, stream, Some(b.peer()), id).await
        },
        async {
            let (stream, _) = tcp.accept().await.unwrap();
            accept(&b, stream, OPEN_TIMEOUT).await
        }
    );
    assert!(d.is_err() && l.is_err(), "{d:?} {l:?}");
    assert_eq!(a.refusals(Refusal::PqOfferStripped), 1);
    assert_eq!(b.refusals(Refusal::PqOfferStripped), 1);
    // The dialer marked the connection for a PQ-only retry, and now offers PQ only to `b`.
    let state = a.pq.as_ref().unwrap();
    assert!(state.take_retry(id));
    assert_eq!(state.dial_protocols(connection_id(), Some(&b.peer())), vec![PQ_PROTOCOL]);
}

/// Transport handle with one dummy protocol.
fn handle(keypair: &Keypair) -> TransportHandle {
    let (tx, _rx) = channel(64);
    let (event_tx, _event_rx) = channel(64);
    std::mem::forget(_rx);
    std::mem::forget(_event_rx);
    TransportHandle {
        executor: Arc::new(DefaultExecutor {}),
        next_substream_id: Default::default(),
        next_connection_id: Default::default(),
        keypair: keypair.clone(),
        tx: event_tx,
        bandwidth_sink: BandwidthSink::new(),
        protocols: HashMap::from_iter([(
            ProtocolName::from("/notif/1"),
            ProtocolContext {
                tx,
                codec: ProtocolCodec::Identity(32),
                fallback_names: Vec::new(),
            },
        )]),
    }
}

fn transport_config(pq: Option<PqConfig>) -> Config {
    transport_config_reuse(pq, false)
}

/// `reuse_port` is on in the node (sc-network's default); repeated dials to one address from
/// the listen port then collide with our own TIME_WAIT entries, so most tests turn it off.
fn transport_config_reuse(pq: Option<PqConfig>, reuse_port: bool) -> Config {
    Config {
        listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
        reuse_port,
        connection_open_timeout: OPEN_TIMEOUT,
        substream_open_timeout: STEP_TIMEOUT,
        silt_pq: pq.map(Arc::new),
        ..Default::default()
    }
}

#[tokio::test]
async fn stripped_offer_retried_pq_only_and_connects() {
    init_tracing();
    // Listener: a plain N1 node accepting twice.
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = tcp.local_addr().unwrap();
    let b_peer = b.peer();
    let listener = tokio::spawn(async move {
        let mut results = Vec::new();
        for _ in 0..2 {
            let (stream, _) = tcp.accept().await.unwrap();
            results.push(accept(&b, stream, OPEN_TIMEOUT).await.map(|c| c.link()));
        }
        (results, b.refusals(Refusal::PqOfferStripped))
    });
    // The attacker strips the first connection only.
    let proxy = stripping_proxy(upstream, 1).await;

    let keypair = Keypair::generate();
    let config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
    let stats = Arc::clone(&config.stats);
    // reuse_port on, as in the node: the redial must not collide with the stripped link.
    let (mut transport, _) =
        TcpTransport::new(handle(&keypair), transport_config_reuse(Some(config), true)).unwrap();
    let address: Multiaddr = format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", proxy.port(), b_peer)
        .parse()
        .unwrap();
    let id = connection_id();
    transport.dial(id, address).unwrap();

    let event = tokio::time::timeout(Duration::from_secs(20), transport.next())
        .await
        .expect("dial finishes")
        .unwrap();
    match event {
        TransportEvent::ConnectionEstablished { peer, .. } => assert_eq!(peer, b_peer),
        other => panic!("expected a connection, got {other:?}"),
    }
    assert_eq!(transport.pending_open.get(&id).unwrap().link(), LinkKind::Pq);
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.pq_retries, 1);
    assert_eq!(stats.refusals(Refusal::PqOfferStripped), 1);

    let (results, listener_stripped) = listener.await.unwrap();
    assert!(results[0].is_err());
    assert_eq!(results[1].as_ref().ok(), Some(&LinkKind::Pq));
    assert_eq!(listener_stripped, 1);
}

#[tokio::test]
async fn persistent_stripping_never_yields_noise() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = tcp.local_addr().unwrap();
    let b_peer = b.peer();
    tokio::spawn(async move {
        loop {
            let (stream, _) = tcp.accept().await.unwrap();
            let _ = accept(&b, stream, OPEN_TIMEOUT).await;
        }
    });
    let proxy = stripping_proxy(upstream, usize::MAX).await;

    let keypair = Keypair::generate();
    let config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
    let stats = Arc::clone(&config.stats);
    let (mut transport, _) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    let address: Multiaddr = format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", proxy.port(), b_peer)
        .parse()
        .unwrap();
    for _ in 0..3 {
        // the first dial detects the strip and retries PQ-only; later dials (sc-network's
        // reconnects) offer PQ-only from the start.
        transport.dial(connection_id(), address.clone()).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(20), transport.next())
            .await
            .expect("dial finishes")
            .unwrap();
        assert!(
            matches!(event, TransportEvent::DialFailure { .. }),
            "expected a failure, got {event:?}"
        );
    }
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.opened_noise, 0);
    assert_eq!(snapshot.pq_retries, 1);
    assert_eq!(stats.refusals(Refusal::PqOfferStripped), 1);
    assert_eq!(stats.refusals(Refusal::PeerNotPqCapable), 3);
}

#[tokio::test]
async fn rolled_back_peer_is_reached_over_noise_again() {
    init_tracing();
    // `a` learned that `b`'s PeerId is PQ-capable, then `b` rolled back to the old release
    // (same Ed25519 key, no PQ-TLS). In hybrid mode `a` must reach it again over Noise once
    // the strip hint has expired (STRIP_HINT_HOLD, 10 min in the node; zero here).
    let a = Node::n1_with_timers(Duration::from_secs(60), Duration::ZERO);
    let b_new = Node::n1(PqMode::Hybrid);
    let b_old = Node {
        keypair: b_new.keypair.clone(),
        pq: None,
        stats: Arc::new(PqStats::default()),
    };
    // teach `a` that b is PQ-capable via a stripped link
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = stripping_proxy(tcp.local_addr().unwrap(), usize::MAX).await;
    let _ = tokio::join!(
        async {
            let stream = TcpStream::connect(proxy).await.unwrap();
            dial(&a, stream, Some(b_new.peer()), connection_id()).await
        },
        async {
            let (stream, _) = tcp.accept().await.unwrap();
            accept(&b_new, stream, OPEN_TIMEOUT).await
        }
    );
    // first dial to the rolled-back node offers PQ only and fails; the refusal makes `a`
    // forget the hint, so the next dial offers Noise too and succeeds.
    let (d, _) = link(&a, &b_old).await;
    assert!(d.is_err());
    let (d, l) = link(&a, &b_old).await;
    assert_link(&d, LinkKind::Noise, b_old.peer());
    assert_link(&l, LinkKind::Noise, a.peer());
    // inbound Noise from the rolled-back node is accepted too
    let (d, l) = link(&b_old, &a).await;
    assert_link(&d, LinkKind::Noise, a.peer());
    assert_link(&l, LinkKind::Noise, b_old.peer());
}

// ---------------------------------------------------------------------------------------------
// handshake limits: slow, oversized, wrong group, per-IP cap
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn silent_peer_times_out() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    let _silent = TcpStream::connect(address).await.unwrap();
    let (stream, _) = tcp.accept().await.unwrap();
    let start = Instant::now();
    let result = accept(&b, stream, Duration::from_secs(1)).await;
    assert!(matches!(result, Err(NegotiationError::Timeout)), "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn stall_inside_tls_hits_the_whole_handshake_timeout() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    let client = tokio::spawn(async move {
        let stream = TcpStream::connect(address).await.unwrap();
        // agree on PQ-TLS, then go silent instead of sending a ClientHello
        let (_, stream) =
            dialer_select_proto(TokioAsyncReadCompatExt::compat(stream), vec![PQ_PROTOCOL], Version::V1)
                .await
                .unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
        drop(stream);
    });
    let (stream, _) = tcp.accept().await.unwrap();
    let start = Instant::now();
    let result = accept(&b, stream, Duration::from_secs(1)).await;
    assert!(matches!(result, Err(NegotiationError::Timeout)), "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(3));
    client.abort();
}

/// Run a hand-made TLS client against an N1 listener after agreeing on PQ-TLS.
async fn raw_tls_client(listener: &Node, groups: &str, cert_padding: usize) -> LinkResult {
    raw_tls_client_with(listener, groups, cert_padding, None).await
}

async fn raw_tls_client_with(
    listener: &Node,
    groups: &str,
    cert_padding: usize,
    ciphersuites: Option<&str>,
) -> LinkResult {
    let ciphersuites = ciphersuites.map(str::to_owned);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    let groups = groups.to_owned();
    let client = tokio::spawn(async move {
        let stream = TcpStream::connect(address).await.unwrap();
        let (_, stream) =
            dialer_select_proto(TokioAsyncReadCompatExt::compat(stream), vec![PQ_PROTOCOL], Version::V1)
                .await
                .unwrap();
        let stream = stream.inner().into_inner();
        let mut seed = [0u8; 32];
        openssl::rand::rand_bytes(&mut seed).unwrap();
        let key = key_from_seed(&seed).unwrap();
        let cert = build_certificate_with_binding(&key, &vec![0x42; cert_padding.max(1)], now())
            .unwrap();
        let mut ctx = SslContextBuilder::new(SslMethod::tls()).unwrap();
        ctx.set_min_proto_version(Some(SslVersion::TLS1_3)).unwrap();
        ctx.set_groups_list(&groups).unwrap();
        if let Some(suites) = &ciphersuites {
            ctx.set_ciphersuites(suites).unwrap();
        }
        ctx.set_certificate(&cert).unwrap();
        ctx.set_private_key(&key).unwrap();
        ctx.set_verify(SslVerifyMode::NONE);
        let ssl = Ssl::new(&ctx.build()).unwrap();
        let mut tls = tokio_openssl::SslStream::new(ssl, stream).unwrap();
        let _ = std::pin::Pin::new(&mut tls).connect().await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    });
    let (stream, _) = tcp.accept().await.unwrap();
    let result = accept(listener, stream, OPEN_TIMEOUT).await;
    client.abort();
    result
}

#[tokio::test]
async fn oversized_certificate_is_refused() {
    init_tracing();
    let b = Node::n1(PqMode::Hybrid);
    let result = raw_tls_client(&b, "X25519MLKEM768", 20 * 1024).await;
    assert!(result.is_err());
    assert_eq!(b.refusals(Refusal::HandshakeFailure), 1);
}

#[tokio::test]
async fn classic_key_exchange_is_refused() {
    init_tracing();
    // Proof that only X25519MLKEM768 is accepted: a client offering only X25519 fails.
    let b = Node::n1(PqMode::Hybrid);
    let result = raw_tls_client(&b, "X25519:P-256", 16).await;
    assert!(result.is_err());
    assert_eq!(b.refusals(Refusal::HandshakeFailure), 1);
}

#[tokio::test]
async fn certificate_without_valid_binding_is_refused() {
    init_tracing();
    // Right group, valid ML-DSA certificate and CertificateVerify, but a junk binding.
    let b = Node::n1(PqMode::Hybrid);
    let result = raw_tls_client(&b, "X25519MLKEM768", 16).await;
    assert!(result.is_err());
    assert_eq!(b.refusals(Refusal::HandshakeFailure), 1);
}

#[tokio::test]
async fn per_ip_cap_on_unfinished_handshakes() {
    init_tracing();
    let keypair = Keypair::generate();
    let mut config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
    config.max_pending_handshakes_per_ip = 2;
    let stats = Arc::clone(&config.stats);
    let (mut transport, listen) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    let port = match listen[0].iter().nth(1) {
        Some(multiaddr::Protocol::Tcp(port)) => port,
        _ => panic!("tcp listen address"),
    };
    let mut silent = Vec::new();
    for _ in 0..3 {
        silent.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let mut pending = 0;
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(500), transport.next()).await
    {
        if let TransportEvent::PendingInboundConnection { connection_id } = event {
            pending += 1;
            transport.accept_pending(connection_id).unwrap();
        }
    }
    assert_eq!(pending, 2);
    assert_eq!(stats.refusals(Refusal::HandshakeLimit), 1);
}

// ---------------------------------------------------------------------------------------------
// clock skew
// ---------------------------------------------------------------------------------------------

#[tokio::test]
async fn clock_skew_within_a_day_is_tolerated() {
    init_tracing();
    // The listener's clock runs 1 day ahead: its certificate's not_before (backdated by 2 days)
    // is still in the dialer's past.
    let a = Node::n1(PqMode::Hybrid);
    let b = Node::from_config(
        Keypair::generate(),
        PqConfig::new(PqMode::Hybrid, GENESIS, None),
        now() + 24 * 60 * 60,
    );
    let (d, l) = link(&a, &b).await;
    assert_link(&d, LinkKind::Pq, b.peer());
    assert_link(&l, LinkKind::Pq, a.peer());
}

#[tokio::test]
async fn clock_far_ahead_is_refused() {
    init_tracing();
    let a = Node::n1(PqMode::Hybrid);
    let b = Node::from_config(
        Keypair::generate(),
        PqConfig::new(PqMode::Hybrid, GENESIS, None),
        now() + 3 * 24 * 60 * 60,
    );
    let (d, _) = link(&a, &b).await;
    assert!(d.is_err());
    assert_eq!(a.refusals(Refusal::HandshakeFailure), 1);
}

#[tokio::test]
async fn per_peer_link_stats_follow_open_and_close() {
    init_tracing();
    let stats = PqStats::default();
    let peer = PeerId::random();
    stats.link_opened(peer, LinkKind::Pq);
    stats.link_opened(peer, LinkKind::Noise);
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.peers, vec![(peer, 1, 1)]);
    stats.link_closed(peer, LinkKind::Pq);
    stats.link_closed(peer, LinkKind::Noise);
    assert!(stats.snapshot().peers.is_empty());
    assert_eq!(stats.snapshot().opened_pq, 1);
}

/// Dial `address` through a fresh TCP transport owned by `keypair`/`state`, `n` times; return
/// the events.
async fn dial_n_times(transport: &mut TcpTransport, address: &Multiaddr, n: usize) -> Vec<TransportEvent> {
    let mut events = Vec::new();
    for _ in 0..n {
        transport.dial(connection_id(), address.clone()).unwrap();
        let event = tokio::time::timeout(Duration::from_secs(20), transport.next())
            .await
            .expect("dial finishes")
            .unwrap();
        events.push(event);
    }
    events
}

#[tokio::test]
async fn stripped_offer_redials_are_rate_limited() {
    init_tracing();
    // Worst case for looping: the strip hint is dropped at once (hold 0), so every dial offers
    // Noise again and gets stripped again. The PQ-only redial still happens at most once per
    // peer per interval, and no dial ever yields a Noise link.
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = tcp.local_addr().unwrap();
    let b_peer = b.peer();
    tokio::spawn(async move {
        loop {
            let (stream, _) = tcp.accept().await.unwrap();
            let _ = accept(&b, stream, OPEN_TIMEOUT).await;
        }
    });
    let proxy = stripping_proxy(upstream, usize::MAX).await;

    let keypair = Keypair::generate();
    let config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
    let stats = Arc::clone(&config.stats);
    let (mut transport, _) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    // swap in short timers: 60 s redial interval, no hint hold
    {
        let state = transport.pq.as_mut().unwrap();
        Arc::get_mut(state).unwrap().set_strip_timers(Duration::from_secs(60), Duration::ZERO);
    }
    let address: Multiaddr = format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", proxy.port(), b_peer)
        .parse()
        .unwrap();
    let events = dial_n_times(&mut transport, &address, 5).await;
    assert!(events.iter().all(|e| matches!(e, TransportEvent::DialFailure { .. })), "{events:?}");
    let snapshot = stats.snapshot();
    assert_eq!(snapshot.opened_noise, 0);
    assert_eq!(snapshot.pq_retries, 1, "one redial per peer per interval");
    // With no hint hold, dials alternate: 1 strip (+ the one redial, refused), 2 strip (no
    // redial: rate-limited), 3 PQ-only (refused, hint dropped), 4 strip, 5 PQ-only.
    assert_eq!(stats.refusals(Refusal::PqOfferStripped), 3);
    assert_eq!(stats.refusals(Refusal::PeerNotPqCapable), 3);
}

#[tokio::test]
async fn strip_hint_is_held_against_forget_loops() {
    init_tracing();
    // Default timers: after one strip, refusals of the PQ-only offer don't make the node
    // forget the hint, so later dials stay PQ-only and are never stripped again.
    let b = Node::n1(PqMode::Hybrid);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = tcp.local_addr().unwrap();
    let b_peer = b.peer();
    tokio::spawn(async move {
        loop {
            let (stream, _) = tcp.accept().await.unwrap();
            let _ = accept(&b, stream, OPEN_TIMEOUT).await;
        }
    });
    let proxy = stripping_proxy(upstream, usize::MAX).await;
    let keypair = Keypair::generate();
    let config = PqConfig::new(PqMode::Hybrid, GENESIS, None);
    let stats = Arc::clone(&config.stats);
    let (mut transport, _) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    let address: Multiaddr = format!("/ip4/127.0.0.1/tcp/{}/p2p/{}", proxy.port(), b_peer)
        .parse()
        .unwrap();
    let _ = dial_n_times(&mut transport, &address, 4).await;
    assert_eq!(stats.refusals(Refusal::PqOfferStripped), 1);
    assert_eq!(stats.snapshot().pq_retries, 1);
    assert_eq!(stats.snapshot().opened_noise, 0);
}

/// The launch node is PQ-only. Even if a Noise link reached `check_noise_link` (multistream
/// never negotiates one), it is refused, with no redial, whatever the remote flag says.
#[test]
fn pq_only_refuses_any_noise_link_without_redial() {
    let node = Node::n1(PqMode::PqOnly);
    let pq = node.pq.as_ref().unwrap();
    let peer = PeerId::random();
    for (role, flag) in [(Role::Dialer, true), (Role::Dialer, false), (Role::Listener, true)] {
        let id = connection_id();
        assert!(pq.check_noise_link(role, id, &peer, flag).is_err());
        assert!(!pq.take_retry(id));
    }
    assert_eq!(pq.listen_protocols(), vec![PQ_PROTOCOL]);
    assert_eq!(pq.dial_protocols(connection_id(), Some(&peer)), vec![PQ_PROTOCOL]);
    assert_eq!(pq.dial_protocols(connection_id(), None), vec![PQ_PROTOCOL]);
    assert_eq!(node.stats.refusals(Refusal::PeerNotPqCapable), 3);
    assert_eq!(node.stats.refusals(Refusal::PqOfferStripped), 0);
}

/// W7 N1-1. yamux keeps its 12-byte frame header inline and the struct moves between polls,
/// so a TLS write retried after WANT_WRITE arrives from another address. Without
/// SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER OpenSSL kills the link ("bad write retry"). This
/// writes yamux-shaped frames (12-byte header, then payload) from two alternating buffers into
/// 4 KiB socket buffers with a slow reader, on a multi-thread runtime, both ways at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tls_survives_moving_write_buffers_under_backpressure() {
    use tokio::io::{AsyncReadExt, AsyncWrite};
    const FRAME: usize = 4096 + 12;
    const TOTAL: usize = 8192 * FRAME; // about 34 MB each way

    let (a, b) = (Node::n1(PqMode::PqOnly), Node::n1(PqMode::PqOnly));
    let (pq_a, pq_b, b_peer) = (a.pq.clone().unwrap(), b.pq.clone().unwrap(), b.peer());
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.set_send_buffer_size(4096).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(8).unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        pq_b.tls_handshake(tcp, Role::Listener, None).await.unwrap().0
    });
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.set_recv_buffer_size(4096).unwrap();
    socket.set_send_buffer_size(4096).unwrap();
    let tcp = socket.connect(address).await.unwrap();
    let (client, peer) = pq_a.tls_handshake(tcp, Role::Dialer, Some(&b_peer)).await.unwrap();
    assert_eq!(peer, b_peer);
    let server = server.await.unwrap();

    // Writes frames; every poll passes the pending bytes from the other of two buffers.
    async fn write_moving<W: AsyncWrite + Unpin>(mut w: W, seed: u8) -> std::io::Result<()> {
        let mut buffers = [vec![0u8; FRAME], vec![0u8; FRAME]];
        let mut flip = 0;
        let mut sent = 0;
        while sent < TOTAL {
            let frame: Vec<u8> = (0..FRAME).map(|i| ((sent + i) as u8) ^ seed).collect();
            for part in [&frame[..12], &frame[12..]] {
                let mut off = 0;
                while off < part.len() {
                    let n = std::future::poll_fn(|cx| {
                        flip ^= 1;
                        let buffer = &mut buffers[flip][..part.len() - off];
                        buffer.copy_from_slice(&part[off..]);
                        std::pin::Pin::new(&mut w).poll_write(cx, buffer)
                    })
                    .await?;
                    off += n;
                }
            }
            sent += frame.len();
        }
        tokio::io::AsyncWriteExt::flush(&mut w).await
    }
    async fn read_slowly<R: tokio::io::AsyncRead + Unpin>(mut r: R, seed: u8) -> std::io::Result<()> {
        let mut buf = vec![0u8; 16 * 1024];
        let mut got = 0usize;
        while got < TOTAL {
            let n = r.read(&mut buf).await?;
            assert!(n > 0, "link closed after {got} bytes");
            for (i, byte) in buf[..n].iter().enumerate() {
                assert_eq!(*byte, ((got + i) as u8) ^ seed, "corrupt byte at {}", got + i);
            }
            got += n;
            if got % (512 * 1024) < n {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        Ok(())
    }
    let (client_r, client_w) = tokio::io::split(client);
    let (server_r, server_w) = tokio::io::split(server);
    let run = async {
        tokio::try_join!(
            tokio::spawn(write_moving(client_w, 0x5a)),
            tokio::spawn(read_slowly(server_r, 0x5a)),
            tokio::spawn(write_moving(server_w, 0xa5)),
            tokio::spawn(read_slowly(client_r, 0xa5)),
        )
    };
    let (w1, r1, w2, r2) = tokio::time::timeout(Duration::from_secs(120), run)
        .await
        .expect("bulk transfer finished in time")
        .expect("tasks ran");
    for result in [w1, r1, w2, r2] {
        result.expect("no TLS error under backpressure (bad write retry?)");
    }
}

/// W7 N1-2: a flood of silent connections from 40 addresses fills the global cap; a new
/// address is refused, while a reserved (exempt) address still completes a PQ handshake on
/// the spawned task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handshake_flood_from_many_addresses_spares_reserved_peers() {
    init_tracing();
    let keypair = Keypair::generate();
    let mut config = PqConfig::new(PqMode::PqOnly, GENESIS, None);
    config.max_pending_handshakes_per_ip = 2;
    config.max_pending_handshakes_total = 16;
    config.exempt_ips.insert("127.0.0.1".parse().unwrap());
    let stats = Arc::clone(&config.stats);
    let (mut transport, listen) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    let port = match listen[0].iter().nth(1) {
        Some(multiaddr::Protocol::Tcp(port)) => port,
        _ => panic!("tcp listen address"),
    };
    let connect_from = |last: u8| async move {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(std::net::SocketAddr::from(([127, 0, 0, last], 0))).unwrap();
        socket.connect(([127, 0, 0, 1], port).into()).await.unwrap()
    };
    let mut silent = Vec::new();
    for last in 2..42u8 {
        for _ in 0..3 {
            silent.push(connect_from(last).await);
        }
    }
    // Drain: accept everything the limits admit.
    let mut admitted = 0;
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(500), transport.next()).await
    {
        if let TransportEvent::PendingInboundConnection { connection_id } = event {
            admitted += 1;
            transport.accept_pending(connection_id).unwrap();
        }
    }
    assert_eq!(admitted, 16, "global cap");
    assert_eq!(stats.refusals(Refusal::HandshakeLimit), 120 - 16);

    // A reserved peer at the exempt address still gets through, during the flood.
    let dialer = Node::n1(PqMode::PqOnly);
    let stream = connect_from(1).await;
    let (dial_result, event) = tokio::join!(
        dial(&dialer, stream, Some(PeerId::from_public_key(&PublicKey::Ed25519(keypair.public()))), connection_id()),
        async {
            loop {
                match tokio::time::timeout(Duration::from_secs(10), transport.next()).await {
                    Ok(Some(TransportEvent::PendingInboundConnection { connection_id })) => {
                        transport.accept_pending(connection_id).unwrap();
                    }
                    Ok(Some(TransportEvent::ConnectionEstablished { peer, .. })) => return Some(peer),
                    Ok(Some(_)) => {}
                    _ => return None,
                }
            }
        }
    );
    assert!(dial_result.is_ok(), "reserved peer handshake: {dial_result:?}");
    assert_eq!(event, Some(dialer.peer()));
    drop(silent);
}

/// W7 L-5: TLS 1.3 cipher suites are AES-256-GCM and ChaCha20-Poly1305 only.
#[tokio::test]
async fn only_256_bit_cipher_suites() {
    init_tracing();
    let (a, b) = (Node::n1(PqMode::PqOnly), Node::n1(PqMode::PqOnly));
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = tcp.local_addr().unwrap();
    let (pq_a, pq_b, b_peer) = (a.pq.clone().unwrap(), b.pq.clone().unwrap(), b.peer());
    let server = tokio::spawn(async move {
        let (stream, _) = tcp.accept().await.unwrap();
        pq_b.tls_handshake(stream, Role::Listener, None).await.unwrap().0
    });
    let stream = TcpStream::connect(address).await.unwrap();
    let (client, _) = pq_a.tls_handshake(stream, Role::Dialer, Some(&b_peer)).await.unwrap();
    let server = server.await.unwrap();
    for tls in [&client, &server] {
        let cipher = tls.ssl().current_cipher().unwrap().standard_name().unwrap();
        assert!(
            cipher == "TLS_AES_256_GCM_SHA384" || cipher == "TLS_CHACHA20_POLY1305_SHA256",
            "{cipher}"
        );
    }
    // A client offering only AES-128-GCM is refused.
    let c = Node::n1(PqMode::PqOnly);
    let result =
        raw_tls_client_with(&c, "X25519MLKEM768", 16, Some("TLS_AES_128_GCM_SHA256")).await;
    assert!(result.is_err());
    assert_eq!(c.refusals(Refusal::HandshakeFailure), 1);
}

/// Port of a transport's first listen address.
fn listen_port(listen: &[Multiaddr]) -> u16 {
    match listen[0].iter().nth(1) {
        Some(multiaddr::Protocol::Tcp(port)) => port,
        _ => panic!("tcp listen address"),
    }
}

/// W7 N1-2: PQ handshakes run on their own tasks, inbound and outbound. Proof: once queued,
/// a handshake finishes while nothing polls the transport (the network worker is busy
/// elsewhere). If a handshake ran inside `poll_next`, the peer would time out here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pq_handshakes_finish_while_the_transport_is_not_polled() {
    init_tracing();

    // Inbound: the transport accepts, then is left alone while the dialer runs the handshake.
    let keypair = Keypair::generate();
    let local = PeerId::from_public_key(&PublicKey::Ed25519(keypair.public()));
    let (mut transport, listen) = TcpTransport::new(
        handle(&keypair),
        transport_config(Some(PqConfig::new(PqMode::PqOnly, GENESIS, None))),
    )
    .unwrap();
    let dialer = Node::n1(PqMode::PqOnly);
    let stream = TcpStream::connect(("127.0.0.1", listen_port(&listen))).await.unwrap();
    match tokio::time::timeout(STEP_TIMEOUT, transport.next()).await {
        Ok(Some(TransportEvent::PendingInboundConnection { connection_id })) => {
            transport.accept_pending(connection_id).unwrap();
        }
        other => panic!("expected a pending inbound connection, got {other:?}"),
    }
    let result = dial(&dialer, stream, Some(local), connection_id()).await;
    assert_link(&result, LinkKind::Pq, local);
    match tokio::time::timeout(STEP_TIMEOUT, transport.next()).await {
        Ok(Some(TransportEvent::ConnectionEstablished { peer, .. })) => {
            assert_eq!(peer, dialer.peer())
        }
        other => panic!("expected the inbound link, got {other:?}"),
    }

    // Outbound: the transport dials, then is left alone while the listener runs the handshake.
    let listener = Node::n1(PqMode::PqOnly);
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address: Multiaddr = format!(
        "/ip4/127.0.0.1/tcp/{}/p2p/{}",
        tcp.local_addr().unwrap().port(),
        listener.peer()
    )
    .parse()
    .unwrap();
    transport.dial(connection_id(), address).unwrap();
    let (stream, _) = tokio::time::timeout(STEP_TIMEOUT, tcp.accept())
        .await
        .expect("the dial runs without the transport being polled")
        .unwrap();
    let result = accept(&listener, stream, OPEN_TIMEOUT).await;
    assert_link(&result, LinkKind::Pq, local);
    match tokio::time::timeout(STEP_TIMEOUT, transport.next()).await {
        Ok(Some(TransportEvent::ConnectionEstablished { peer, .. })) => {
            assert_eq!(peer, listener.peer())
        }
        other => panic!("expected the outbound link, got {other:?}"),
    }
}

/// W7 N1-2 load test: 56 handshakes stall inside PQ-TLS (multistream agreed, then silence)
/// from 7 addresses at the per-address cap. While they hang, the network worker keeps
/// working: 8 honest peers from other addresses all link within a few seconds. Then the
/// whole-handshake timeout frees every stalled slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn network_worker_keeps_linking_while_handshakes_stall() {
    init_tracing();
    const STALLED_ADDRESSES: u8 = 7;
    const PER_ADDRESS: usize = 8; // DEFAULT_MAX_PENDING_HANDSHAKES_PER_IP
    const STALLED: usize = STALLED_ADDRESSES as usize * PER_ADDRESS;
    const HONEST: u8 = 8;

    let keypair = Keypair::generate();
    let local = PeerId::from_public_key(&PublicKey::Ed25519(keypair.public()));
    let (mut transport, listen) = TcpTransport::new(
        handle(&keypair),
        transport_config(Some(PqConfig::new(PqMode::PqOnly, GENESIS, None))),
    )
    .unwrap();
    let pq = transport.pq.clone().unwrap();
    let port = listen_port(&listen);
    let connect_from = move |last: u8| async move {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(std::net::SocketAddr::from(([127, 0, 0, last], 0))).unwrap();
        socket.connect(([127, 0, 0, 1], port).into()).await.unwrap()
    };

    // Stalled clients: agree on PQ-TLS, then never send a ClientHello.
    let mut stalled = Vec::new();
    for last in 2..2 + STALLED_ADDRESSES {
        for _ in 0..PER_ADDRESS {
            let stream = connect_from(last).await;
            stalled.push(tokio::spawn(async move {
                let (_, stream) = dialer_select_proto(
                    TokioAsyncReadCompatExt::compat(stream),
                    vec![PQ_PROTOCOL],
                    Version::V1,
                )
                .await
                .unwrap();
                tokio::time::sleep(Duration::from_secs(60)).await;
                drop(stream);
            }));
        }
    }
    let stall_start = Instant::now();
    let mut admitted = 0;
    while admitted < STALLED {
        match tokio::time::timeout(STEP_TIMEOUT, transport.next()).await {
            Ok(Some(TransportEvent::PendingInboundConnection { connection_id })) => {
                transport.accept_pending(connection_id).unwrap();
                admitted += 1;
            }
            other => panic!("stalled connection {admitted}: {other:?}"),
        }
    }
    assert_eq!(pq.pending_handshakes(), STALLED);

    // Honest peers link while every stalled handshake is still pending.
    let start = Instant::now();
    let dialers: Vec<Node> = (0..HONEST).map(|_| Node::n1(PqMode::PqOnly)).collect();
    let dials = futures::future::join_all(dialers.iter().enumerate().map(|(i, node)| async move {
        let stream = connect_from(20 + i as u8).await;
        dial(node, stream, Some(local), connection_id()).await
    }));
    let worker = async {
        let mut linked = HashSet::new();
        while linked.len() < HONEST as usize {
            match tokio::time::timeout(STEP_TIMEOUT, transport.next()).await {
                Ok(Some(TransportEvent::PendingInboundConnection { connection_id })) => {
                    transport.accept_pending(connection_id).unwrap();
                }
                Ok(Some(TransportEvent::ConnectionEstablished { peer, .. })) => {
                    linked.insert(peer);
                }
                other => panic!("honest peers ({} linked): {other:?}", linked.len()),
            }
        }
        linked
    };
    let (results, linked) = tokio::join!(dials, worker);
    let took = start.elapsed();
    for result in &results {
        assert_link(result, LinkKind::Pq, local);
    }
    let expected: HashSet<PeerId> = dialers.iter().map(Node::peer).collect();
    assert_eq!(linked, expected);
    assert!(took < Duration::from_secs(2), "honest peers took {took:?}");
    // Still inside every stalled handshake's timeout: they all still hold their slots.
    assert!(stall_start.elapsed() < Duration::from_millis(2500), "setup too slow");
    assert_eq!(pq.pending_handshakes(), STALLED, "stalled handshakes still hold their slots");

    // The whole-handshake timeout ends every stalled handshake and frees its slot.
    let deadline = stall_start + OPEN_TIMEOUT + Duration::from_secs(3);
    while pq.pending_handshakes() > 0 {
        assert!(Instant::now() < deadline, "{} stalled slots not freed", pq.pending_handshakes());
        let _ = tokio::time::timeout(Duration::from_millis(100), transport.next()).await;
    }
    for client in stalled {
        client.abort();
    }
}

/// Attacker for the W7 N1-2b tests: from 127.0.0.`last`, keep one PQ handshake stalled inside
/// PQ-TLS at all times (agree on PQ-TLS, then silence until the listener drops it, then again).
async fn stalling_attacker(last: u8, port: u16, stop: Arc<std::sync::atomic::AtomicBool>) {
    use futures::AsyncReadExt;
    while !stop.load(Ordering::Relaxed) {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::from(([127, 0, 0, last], 0))).unwrap();
        if let Ok(stream) = socket.connect(([127, 0, 0, 1], port).into()).await {
            let select = dialer_select_proto(
                TokioAsyncReadCompatExt::compat(stream),
                vec![PQ_PROTOCOL],
                Version::V1,
            );
            if let Ok(Ok((_, mut stream))) = tokio::time::timeout(Duration::from_secs(5), select).await {
                let mut byte = [0u8; 1];
                let _ = tokio::time::timeout(Duration::from_secs(60), stream.read(&mut byte)).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// While stalling attackers (`per_address` each from 127.0.0.`attackers`) hold handshakes for
/// the whole test, an honest peer from a fresh address must link within 2 s, `rounds` times.
async fn honest_peers_link_through_stall_flood(
    config: PqConfig,
    attackers: std::ops::Range<u8>,
    per_address: usize,
    rounds: u8,
) {
    init_tracing();
    let keypair = Keypair::generate();
    let local = PeerId::from_public_key(&PublicKey::Ed25519(keypair.public()));
    let (mut transport, listen) =
        TcpTransport::new(handle(&keypair), transport_config(Some(config))).unwrap();
    let pq = transport.pq.clone().unwrap();
    let port = listen_port(&listen);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut tasks = Vec::new();
    for last in attackers {
        for _ in 0..per_address {
            tasks.push(tokio::spawn(stalling_attacker(last, port, Arc::clone(&stop))));
        }
    }
    // Run the worker: accept whatever is admitted; report established peers.
    async fn drive(transport: &mut TcpTransport, until: Instant, want: Option<PeerId>) -> bool {
        while Instant::now() < until {
            match tokio::time::timeout_at(until.into(), transport.next()).await {
                Ok(Some(TransportEvent::PendingInboundConnection { connection_id })) => {
                    let _ = transport.accept_pending(connection_id);
                }
                Ok(Some(TransportEvent::ConnectionEstablished { peer, .. })) => {
                    if Some(peer) == want {
                        return true;
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => panic!("transport ended"),
                Err(_) => break,
            }
        }
        false
    }
    // Let the attackers fill their slots and age past the eviction age.
    drive(&mut transport, Instant::now() + Duration::from_millis(1500), None).await;
    let held = pq.pending_handshakes();
    assert!(held >= per_address * 4, "attackers hold only {held} slots");
    for round in 0..rounds {
        let dialer = Node::n1(PqMode::PqOnly);
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind(SocketAddr::from(([127, 0, 1, 1 + round], 0))).unwrap();
        let stream = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
        let (result, linked) = tokio::join!(
            tokio::time::timeout(Duration::from_secs(2), dial(&dialer, stream, Some(local), connection_id())),
            drive(&mut transport, deadline, Some(dialer.peer())),
        );
        let held = pq.pending_handshakes();
        match result {
            Ok(result) => assert_link(&result, LinkKind::Pq, local),
            Err(_) => panic!("round {round}: honest dial timed out ({held} slots held by the flood)"),
        }
        assert!(linked, "round {round}: honest peer not linked within 2 s ({held} slots held)");
        // Keep the flood going between rounds (stalled handshakes time out and come back).
        drive(&mut transport, Instant::now() + Duration::from_millis(1500), None).await;
    }
    stop.store(true, Ordering::Relaxed);
    for task in tasks {
        task.abort();
    }
}

/// W7 N1-2b: 8 IPv4 addresses with 8 stalled handshakes each (64, the old global cap) can't
/// lock out an honest peer from another address. Default limits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_ipv4s_of_stalled_handshakes_do_not_lock_out_honest_peers() {
    honest_peers_link_through_stall_flood(
        PqConfig::new(PqMode::PqOnly, GENESIS, None),
        2..10,
        8,
        6,
    )
    .await;
}

/// W7 N1-2b: when stalled handshakes do fill every slot (a small table here: 16 slots, held by
/// 8 addresses with 2 each), an honest newcomer evicts the oldest stalled handshake of the
/// busiest prefix instead of being refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_slot_table_evicts_stalled_handshakes_for_honest_peers() {
    let mut config = PqConfig::new(PqMode::PqOnly, GENESIS, None);
    config.max_pending_handshakes_per_ip = 2;
    config.max_pending_handshakes_total = 16;
    honest_peers_link_through_stall_flood(config, 2..10, 2, 6).await;
}

/// W7 N1-2b: 8 IPv6 /64s from one /48 with 8 unfinished handshakes each (64, the old global
/// cap) can't lock out a peer from another prefix: the /48 shares one cap. Through the real
/// admission path, repeated.
#[tokio::test]
async fn one_ipv6_slash_48_cannot_fill_the_slot_table() {
    init_tracing();
    let node = Node::n1(PqMode::PqOnly);
    let pq = node.pq.clone().unwrap();
    let mut held = Vec::new();
    for net in 0..8u16 {
        for host in 0..8u16 {
            let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 0x77, net, 0, 0, 0, host + 1);
            if let Some(slot) = pq.reserve_inbound(ip.into()) {
                held.push(slot);
            }
        }
    }
    assert!(held.len() < 64, "one /48 took {} slots", held.len());
    for round in 0..5u16 {
        let honest = std::net::Ipv6Addr::new(0x2001, 0xdb8, 0x78 + round, 1, 0, 0, 0, 1);
        assert!(pq.reserve_inbound(honest.into()).is_some(), "round {round}: honest peer refused");
        let honest = std::net::Ipv4Addr::new(198, 51, 100, 1 + round as u8);
        assert!(pq.reserve_inbound(honest.into()).is_some(), "round {round}: IPv4 peer refused");
    }
    drop(held);
}
