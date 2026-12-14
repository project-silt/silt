// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! The process-wide Silt N1 setting (its own test binary: it changes global state).
//!
//! W7 condition (1): write-once, fail closed, never silently stock Noise.

use litep2p::{
    config::ConfigBuilder,
    crypto::ed25519::Keypair,
    silt_pq::{self, PqConfig, PqMode},
    transport::tcp::config::Config as TcpConfig,
    Litep2p,
};

const GENESIS: [u8; 32] = [0x51; 32];

#[tokio::test]
async fn install_is_write_once_and_picked_up_by_default_tcp_config() {
    // invalid settings are refused before anything is installed
    assert!(silt_pq::install(PqConfig::new(PqMode::Hybrid, [0; 32], None)).is_err());
    assert!(silt_pq::installed().is_none());
    assert!(!silt_pq::is_active());

    let mut config = PqConfig::new(PqMode::PqOnly, GENESIS, None);
    config.add_pin(litep2p::PeerId::random(), [7; 32]).unwrap();
    let installed = silt_pq::install(config.clone()).unwrap();
    // same values again: fine, same instance
    let again = silt_pq::install(config.clone()).unwrap();
    assert!(std::sync::Arc::ptr_eq(&installed, &again));
    // different values: refused
    assert!(silt_pq::install(PqConfig::new(PqMode::Hybrid, GENESIS, None)).is_err());
    let mut other_pins = config.clone();
    other_pins.pins.clear();
    assert!(silt_pq::install(other_pins).is_err());

    // A default TCP config (what sc-network passes) picks up the installed setting.
    let _node = Litep2p::new(
        ConfigBuilder::new()
            .with_keypair(Keypair::generate())
            .with_tcp(TcpConfig {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
                ..Default::default()
            })
            .with_websocket(Default::default())
            .build(),
    )
    .unwrap();
    assert!(silt_pq::is_active());

    // Without a TCP transport, an installed setting is an error (fail closed).
    assert!(Litep2p::new(ConfigBuilder::new().with_keypair(Keypair::generate()).build()).is_err());
}
