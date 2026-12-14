//! Silt N1: post-quantum encryption between upgraded nodes (silt/PQNET-N1.md).
//!
//! The node checks the network settings, installs the litep2p PQ setting before the network
//! starts, refuses to run if the network didn't pick it up (fail closed), and exports
//! per-peer link security to Prometheus.

use litep2p::silt_pq::{self, KeyPin, PqConfig, PqMode};
use sc_service::Configuration;
use std::{collections::HashMap, str::FromStr, sync::Arc, time::Duration};
use substrate_prometheus_endpoint::{
    register, Counter, CounterVec, GaugeVec, Opts, PrometheusError, Registry, U64,
};

const LOG_TARGET: &str = "silt-pqnet";

/// N1 options from the command line.
#[derive(Clone, Debug)]
pub struct PqOptions {
    pub mode: PqMode,
    pub pins: Vec<(litep2p::PeerId, KeyPin)>,
    pub max_pending_handshakes_per_ip: usize,
}

impl Default for PqOptions {
    fn default() -> Self {
        Self {
            mode: PqMode::Hybrid,
            pins: Vec::new(),
            max_pending_handshakes_per_ip: silt_pq::DEFAULT_MAX_PENDING_HANDSHAKES_PER_IP,
        }
    }
}

impl PqOptions {
    /// Parse `--pq-network`, `--pq-peer-pin` and the per-IP cap. Any malformed value is an
    /// error, so the node refuses to start.
    pub fn parse(mode: &str, pins: &[String], max_pending: usize) -> Result<Self, String> {
        let mode = PqMode::parse(mode)
            .ok_or_else(|| format!("--pq-network must be hybrid or pq-only, not {mode:?}"))?;
        if max_pending == 0 {
            return Err("--pq-max-pending-handshakes-per-ip must be at least 1".into());
        }
        let mut parsed = Vec::new();
        for value in pins {
            let (peer, pin) = value
                .split_once('=')
                .ok_or_else(|| format!("--pq-peer-pin {value:?}: expected <PEER_ID>=<PIN>"))?;
            let peer = litep2p::PeerId::from_str(peer.trim())
                .map_err(|e| format!("--pq-peer-pin {value:?}: bad peer id: {e:?}"))?;
            let pin = silt_pq::parse_pin(pin).map_err(|e| format!("--pq-peer-pin {value:?}: {e}"))?;
            parsed.push((peer, pin));
        }
        Ok(Self {
            mode,
            pins: parsed,
            max_pending_handshakes_per_ip: max_pending,
        })
    }
}

/// Protocols that would carry node links outside the PQ TCP transport.
const NON_TCP_PROTOCOLS: [&str; 8] =
    ["ws", "wss", "quic", "quic-v1", "webrtc", "webrtc-direct", "webtransport", "tls"];

/// Multiaddr protocols followed by a value segment.
const VALUE_PROTOCOLS: [&str; 10] =
    ["ip4", "ip6", "dns", "dns4", "dns6", "dnsaddr", "tcp", "udp", "p2p", "certhash"];

/// The first non-TCP transport protocol named in `address`, if any.
pub fn non_tcp_protocol(address: &str) -> Option<&'static str> {
    let mut segments = address.split('/').filter(|s| !s.is_empty());
    while let Some(segment) = segments.next() {
        if let Some(found) = NON_TCP_PROTOCOLS.iter().find(|p| **p == segment) {
            return Some(found);
        }
        if VALUE_PROTOCOLS.contains(&segment) {
            segments.next();
        }
    }
    None
}

/// Check the network settings before anything starts: litep2p only, TCP only.
pub fn check_network_config(config: &Configuration) -> Result<(), String> {
    if matches!(config.network.network_backend, sc_network::config::NetworkBackendType::Libp2p) {
        return Err("--network-backend libp2p is refused: Silt node links need the litep2p \
                    backend for post-quantum encryption (silt/PQNET-N1.md)"
            .into());
    }
    let net = &config.network;
    let lists: [(&str, Vec<String>); 4] = [
        ("--listen-addr", net.listen_addresses.iter().map(|a| a.to_string()).collect()),
        ("--public-addr", net.public_addresses.iter().map(|a| a.to_string()).collect()),
        ("--bootnodes / chain spec bootNodes", net.boot_nodes.iter().map(|a| a.to_string()).collect()),
        (
            "--reserved-nodes",
            net.default_peers_set.reserved_nodes.iter().map(|a| a.to_string()).collect(),
        ),
    ];
    for (flag, addresses) in lists {
        for address in addresses {
            if let Some(protocol) = non_tcp_protocol(&address) {
                return Err(format!(
                    "{flag} {address}: /{protocol} is refused; Silt node links are TCP only \
                     (post-quantum TLS or Noise over plain TCP, silt/PQNET-N1.md)"
                ));
            }
        }
    }
    Ok(())
}

fn to_litep2p(peer: &sc_network::PeerId) -> Result<litep2p::PeerId, String> {
    litep2p::PeerId::from_bytes(&peer.to_bytes()).map_err(|e| format!("peer id {peer}: {e:?}"))
}

/// Build the litep2p PQ setting and install it (write-once). In pq-only mode every reserved
/// and boot node must be pinned.
pub fn install(
    config: &Configuration,
    genesis_hash: [u8; 32],
    options: &PqOptions,
) -> Result<Arc<PqConfig>, String> {
    let mut pq = PqConfig::new(options.mode, genesis_hash, config.network.net_config_path.clone());
    pq.max_pending_handshakes_per_ip = options.max_pending_handshakes_per_ip;
    for (peer, pin) in &options.pins {
        pq.add_pin(*peer, *pin)?;
    }
    if pq.seed_dir.is_none() {
        log::warn!(
            target: LOG_TARGET,
            "no network directory: using a throwaway post-quantum key (its pin changes on restart)"
        );
    }

    let mut must_pin: Vec<(String, litep2p::PeerId)> = Vec::new();
    for node in &config.network.boot_nodes {
        must_pin.push((format!("boot node {node}"), to_litep2p(&node.peer_id)?));
    }
    for node in &config.network.default_peers_set.reserved_nodes {
        must_pin.push((format!("reserved node {node}"), to_litep2p(&node.peer_id)?));
    }
    let mut missing = Vec::new();
    for (what, peer) in &must_pin {
        if !pq.pins.contains_key(peer) {
            missing.push(what.clone());
        }
    }
    match options.mode {
        PqMode::PqOnly if !missing.is_empty() => {
            return Err(format!(
                "--pq-network pq-only needs a --pq-peer-pin for every reserved, sentry and boot \
                 node; missing: {}",
                missing.join(", ")
            ));
        }
        PqMode::Hybrid =>
            for what in &missing {
                log::warn!(
                    target: LOG_TARGET,
                    "{what} has no --pq-peer-pin: its post-quantum key is bound only by its \
                     Ed25519 identity (required before --pq-network pq-only)"
                );
            },
        PqMode::PqOnly => {}
    }
    let pins: HashMap<_, _> = pq.pins.clone();
    for (peer, pins) in pins {
        let shown: Vec<String> = pins.iter().map(|p| silt_pq::hex(p)).collect();
        log::info!(target: LOG_TARGET, "pinned peer {peer}: {}", shown.join(", "));
    }

    let installed = silt_pq::install(pq)?;
    log::info!(
        target: LOG_TARGET,
        "node links: {} (post-quantum encryption between upgraded nodes; {})",
        options.mode,
        match options.mode {
            PqMode::Hybrid => "older nodes still connect over Noise",
            PqMode::PqOnly => "Noise refused both ways",
        }
    );
    Ok(installed)
}

/// After the network is built: refuse to run if litep2p didn't take the PQ setting.
pub fn ensure_active() -> Result<(), String> {
    if silt_pq::is_active() {
        Ok(())
    } else {
        Err("Silt post-quantum networking did not start; refusing to run without it".into())
    }
}

struct Metrics {
    peer_links: GaugeVec<U64>,
    peers: GaugeVec<U64>,
    refusals: CounterVec<U64>,
    opened: CounterVec<U64>,
    retries: CounterVec<U64>,
}

impl Metrics {
    fn register(registry: &Registry) -> Result<Self, PrometheusError> {
        Ok(Self {
            peer_links: register(
                GaugeVec::new(
                    Opts::new("silt_pqnet_peer_links", "Open links per peer and transport (pq or noise)"),
                    &["peer_id", "transport"],
                )?,
                registry,
            )?,
            peers: register(
                GaugeVec::new(
                    Opts::new("silt_pqnet_peers", "Peers with at least one open link of this transport"),
                    &["transport"],
                )?,
                registry,
            )?,
            refusals: register(
                CounterVec::new(
                    Opts::new("silt_pqnet_refusals_total", "Links refused, by reason"),
                    &["reason"],
                )?,
                registry,
            )?,
            opened: register(
                CounterVec::new(
                    Opts::new("silt_pqnet_links_opened_total", "Links opened, by transport"),
                    &["transport"],
                )?,
                registry,
            )?,
            retries: register(
                CounterVec::new(
                    Opts::new(
                        "silt_pqnet_pq_retries_total",
                        "Dials retried PQ-only after a stripped PQ offer",
                    ),
                    &[],
                )?,
                registry,
            )?,
        })
    }
}

fn bump(counter: &Counter<U64>, target: u64) {
    let current = counter.get();
    if target > current {
        counter.inc_by(target - current);
    }
}

/// Export the per-peer transport metric every 5 s, and log a one-line summary every 10 min.
pub async fn run_metrics(config: Arc<PqConfig>, registry: Option<Registry>) {
    let metrics = match registry.as_ref().map(Metrics::register) {
        Some(Ok(metrics)) => Some(metrics),
        Some(Err(error)) => {
            log::warn!(target: LOG_TARGET, "PQ network metrics not registered: {error}");
            None
        }
        None => None,
    };
    let mut ticks = 0u64;
    loop {
        let snapshot = config.stats.snapshot();
        if let Some(m) = &metrics {
            m.peer_links.reset();
            let (mut pq_peers, mut noise_peers) = (0u64, 0u64);
            for (peer, pq, noise) in &snapshot.peers {
                let peer = peer.to_string();
                if *pq > 0 {
                    pq_peers += 1;
                    m.peer_links.with_label_values(&[peer.as_str(), "pq"]).set(*pq as u64);
                }
                if *noise > 0 {
                    noise_peers += 1;
                    m.peer_links.with_label_values(&[peer.as_str(), "noise"]).set(*noise as u64);
                }
            }
            m.peers.with_label_values(&["pq"]).set(pq_peers);
            m.peers.with_label_values(&["noise"]).set(noise_peers);
            for (reason, count) in &snapshot.refusals {
                bump(&m.refusals.with_label_values(&[*reason]), *count);
            }
            bump(&m.opened.with_label_values(&["pq"]), snapshot.opened_pq);
            bump(&m.opened.with_label_values(&["noise"]), snapshot.opened_noise);
            bump(&m.retries.with_label_values(&[]), snapshot.pq_retries);
        }
        if ticks % 120 == 0 {
            let pq = snapshot.peers.iter().filter(|(_, q, _)| *q > 0).count();
            let noise = snapshot.peers.iter().filter(|(_, _, n)| *n > 0).count();
            let refused: u64 = snapshot.refusals.iter().map(|(_, c)| c).sum();
            log::info!(
                target: LOG_TARGET,
                "peer links: {pq} post-quantum, {noise} Noise; refused since start: {refused}"
            );
        }
        ticks += 1;
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_tcp_protocols_are_found() {
        assert_eq!(non_tcp_protocol("/ip4/1.2.3.4/tcp/30333/ws"), Some("ws"));
        assert_eq!(non_tcp_protocol("/dns4/a.example/tcp/443/wss/p2p/12D3"), Some("wss"));
        assert_eq!(non_tcp_protocol("/ip4/1.2.3.4/udp/1/quic-v1"), Some("quic-v1"));
        assert_eq!(non_tcp_protocol("/ip4/1.2.3.4/tcp/30333/p2p/12D3KooW"), None);
        // a host literally named "ws" is a value, not a protocol
        assert_eq!(non_tcp_protocol("/dns4/ws/tcp/30333"), None);
    }

    #[test]
    fn options_parse_and_refuse_malformed_pins() {
        let peer = litep2p::PeerId::random();
        let pin = "ab".repeat(32);
        let ok = PqOptions::parse("pq-only", &[format!("{peer}={pin}")], 8).unwrap();
        assert_eq!(ok.mode, PqMode::PqOnly);
        assert_eq!(ok.pins, vec![(peer, [0xab; 32])]);
        assert!(PqOptions::parse("hybrid", &[format!("{peer}")], 8).is_err());
        assert!(PqOptions::parse("hybrid", &[format!("{peer}=abc")], 8).is_err());
        assert!(PqOptions::parse("hybrid", &[format!("nope={pin}")], 8).is_err());
        assert!(PqOptions::parse("noise", &[], 8).is_err());
        assert!(PqOptions::parse("hybrid", &[], 0).is_err());
    }
}
