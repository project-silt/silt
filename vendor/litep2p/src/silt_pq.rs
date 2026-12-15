// Copyright 2026 Silt contributors. MIT, like the rest of litep2p.

//! Silt N1: post-quantum encryption between upgraded nodes (silt/PQNET-N1.md).
//!
//! The TCP transport offers two security protocols on one port, in this order:
//!
//! 1. `/silt/pq-tls/1`: TLS 1.3 (OpenSSL), key exchange `X25519MLKEM768` only, signatures
//!    `mldsa65` only, self-signed ML-DSA-65 certificates, no session tickets or resumption;
//! 2. `/noise`: stock libp2p Noise, for nodes that haven't upgraded (hybrid mode only).
//!
//! The PeerId stays the Ed25519 one. Each certificate carries a binding extension in which the
//! node's Ed25519 key signs `(domain, version, genesis hash, Ed25519 key, ML-DSA SPKI)`. TLS
//! CertificateVerify proves the ML-DSA key; the binding ties it to the PeerId. Optional pins
//! (SHA-256 of the DER ML-DSA-65 SubjectPublicKeyInfo) make a peer's ML-DSA key mandatory.
//!
//! N1 nodes also put a "PQ-capable" flag in the Noise payload. If two N1 nodes end up on
//! Noise, someone stripped the PQ offer: both ends close the link and the dialer retries
//! offering PQ-TLS only.

use crate::{
    config::Role,
    crypto::{ed25519::Keypair, PublicKey},
    error::NegotiationError,
    types::ConnectionId,
    PeerId,
};

use openssl::{
    asn1::{Asn1Object, Asn1OctetString, Asn1Time},
    bn::BigNum,
    hash::MessageDigest,
    pkey::{KeyType, PKey, Private},
    rand::rand_bytes,
    sha::sha256,
    ssl::{
        Ssl, SslContext, SslContextBuilder, SslMethod, SslMode, SslSessionCacheMode,
        SslVerifyMode, SslVersion,
    },
    x509::{X509Extension, X509NameBuilder, X509},
};
use futures::future::{AbortHandle, AbortRegistration};
use parking_lot::Mutex;
use tokio::net::TcpStream;
use tokio_openssl::SslStream;
use zeroize::Zeroizing;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt,
    io::{self, ErrorKind, Read, Write},
    net::IpAddr,
    path::{Path, PathBuf},
    pin::Pin as StdPin,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Logging target for the file.
const LOG_TARGET: &str = "litep2p::silt-pq";

/// Multistream name of the post-quantum security protocol.
pub const PQ_PROTOCOL: &str = "/silt/pq-tls/1";

/// Multistream name of the classic security protocol.
pub const NOISE_PROTOCOL: &str = "/noise";

/// Name of the ML-DSA-65 seed file inside the network config directory.
pub const SEED_FILE: &str = "peer-ml-dsa-65.seed";

/// Domain separator of the Ed25519 binding signature.
pub const BINDING_DOMAIN: &[u8] = b"silt-pqnet-n1/ed25519-binds-ml-dsa-65";

/// Version byte of the binding extension.
pub const BINDING_VERSION: u8 = 1;

/// OID of the binding extension (`2.25.<UUID 5e1c7a1e-0b5d-4e57-9c2a-1d2f0a9b3c41>`).
pub const BINDING_OID: &str = "2.25.125095292750154723328242760155641101377";

/// DER contents of [`BINDING_OID`] (checked against OpenSSL's encoding in the tests).
pub const BINDING_OID_DER: [u8; 20] = [
    0x69, 0x81, 0xbc, 0x9c, 0xbd, 0x87, 0xc1, 0xb5, 0xea, 0xb9, 0xaf, 0x9c, 0x95, 0x87, 0xa5, 0xf0,
    0xd4, 0xec, 0xf8, 0x41,
];

/// Largest peer certificate accepted, in DER bytes (an N1 certificate is about 5.5 KB).
pub const MAX_CERT_LEN: usize = 16 * 1024;

/// Default cap on unfinished inbound handshakes from one address prefix (an IPv4 address or
/// an IPv6 /64, W7 N1-2).
pub const DEFAULT_MAX_PENDING_HANDSHAKES_PER_IP: usize = 8;

/// Default cap on all unfinished inbound handshakes together (W7 N1-2, N1-2b). Generous: the
/// rate buckets are the CPU limit; this only bounds memory and sockets.
pub const DEFAULT_MAX_PENDING_HANDSHAKES_TOTAL: usize = 256;

/// Default cap on unfinished inbound handshakes from one IPv6 /48, across its /64s (W7 N1-2b).
pub const DEFAULT_MAX_PENDING_HANDSHAKES_PER_IPV6_48: usize = 16;

/// Default limit on a whole inbound PQ handshake (multistream, PQ-TLS, yamux), W7 N1-2b. An
/// honest one takes a few round trips; a stalled one holds its slot no longer than this.
pub const DEFAULT_INBOUND_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);

/// When every slot is taken, a newcomer may evict an unfinished handshake at least this old
/// from the prefix holding the most slots (W7 N1-2b), so stalled handshakes can't lock out
/// honest peers.
pub const EVICT_AFTER: Duration = Duration::from_secs(1);

/// Default token bucket on inbound handshake starts per prefix: (per second, burst).
pub const DEFAULT_HANDSHAKE_RATE_PER_PREFIX: (u32, u32) = (10, 20);

/// Default token bucket on all inbound handshake starts: (per second, burst). One server-side
/// handshake costs about 0.6 ms of CPU (ML-KEM encapsulation and one ML-DSA-65 signature), so
/// 200 per second is about an eighth of a core.
pub const DEFAULT_HANDSHAKE_RATE_TOTAL: (u32, u32) = (200, 200);

/// Most address prefixes tracked by the handshake limits (bounded memory under address spray).
const MAX_TRACKED_PREFIXES: usize = 8192;

/// Unfinished handshakes allowed from exempt addresses (reserved and boot nodes), per address.
const EXEMPT_MAX_PENDING_PER_ADDRESS: usize = 32;

/// Backdating of the certificate's `not_before` (PQN-1), in seconds.
pub const NOT_BEFORE_BACKDATE_SECS: i64 = 2 * 24 * 60 * 60;

/// Certificate lifetime after `not_before`, in days.
const CERT_LIFETIME_DAYS: i64 = 3650;

/// Largest number of peers remembered as PQ-capable (learned from Noise flags).
const MAX_KNOWN_PQ_PEERS: usize = 8192;

/// At most one PQ-only redial per peer in this interval after a stripped offer. Without a
/// redial, sc-network's own reconnect (with its backoff) still dials PQ-only.
pub const STRIP_RETRY_INTERVAL: Duration = Duration::from_secs(60);

/// After a stripped offer from a peer, keep offering it PQ-TLS only for at least this long,
/// even if a PQ-only offer is refused (so a stripping attacker can't make the node forget the
/// hint and loop: strip, redial, refuse, forget, strip …).
pub const STRIP_HINT_HOLD: Duration = Duration::from_secs(600);

/// OpenSSL this build must run with (`OPENSSL_VERSION_NUMBER`, 0xMNN00PP0): 3.5.10 from the
/// signed release tarball via vendor/openssl-src (silt/openssl/README.md). The node refuses
/// PQ networking with any other.
pub const EXPECTED_OPENSSL_VERSION_NUMBER: i64 = 0x3050_00a0;

/// Check the linked OpenSSL against [`EXPECTED_OPENSSL_VERSION_NUMBER`].
pub fn check_openssl_version() -> io::Result<&'static str> {
    let version = openssl::version::version();
    let number = openssl::version::number() as i64;
    if number != EXPECTED_OPENSSL_VERSION_NUMBER {
        return Err(other(format!(
            "linked {version} (0x{number:08x}), expected 0x{EXPECTED_OPENSSL_VERSION_NUMBER:08x}; \
             refusing post-quantum networking with an unexpected OpenSSL"
        )));
    }
    Ok(version)
}

/// TLS 1.3 cipher suites allowed on PQ-TLS links (W7 L-5).
pub const TLS_CIPHERSUITES: &str = "TLS_AES_256_GCM_SHA384:TLS_CHACHA20_POLY1305_SHA256";

/// Only key exchange group allowed on PQ-TLS links.
pub const TLS_GROUP: &str = "X25519MLKEM768";

/// Only signature algorithm allowed on PQ-TLS links.
pub const TLS_SIGALG: &str = "mldsa65";

/// Size of an Ed25519 signature.
const ED25519_SIG_LEN: usize = 64;

/// SHA-256 of a DER ML-DSA-65 SubjectPublicKeyInfo.
pub type KeyPin = [u8; 32];

/// Node setting `--pq-network`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PqMode {
    /// Offer PQ-TLS first and accept Noise from nodes that don't speak it.
    Hybrid,
    /// PQ-TLS only, in both directions.
    PqOnly,
}

impl PqMode {
    /// Parse `hybrid` or `pq-only`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "hybrid" => Some(Self::Hybrid),
            "pq-only" => Some(Self::PqOnly),
            _ => None,
        }
    }
}

impl fmt::Display for PqMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Hybrid => "hybrid",
            Self::PqOnly => "pq-only",
        })
    }
}

/// Security of one established link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkKind {
    /// TLS 1.3 with X25519MLKEM768 and ML-DSA-65.
    Pq,
    /// Classic Noise.
    Noise,
}

impl LinkKind {
    /// Metric label.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Pq => "pq",
            Self::Noise => "noise",
        }
    }
}

/// Why a link was refused. Labels never contain remote-controlled text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The peer's binding names another chain.
    WrongGenesis,
    /// A pinned peer presented another ML-DSA key.
    PinMismatch,
    /// A peer that must use PQ-TLS (pq-only mode, pinned, or known PQ-capable) only spoke Noise.
    PeerNotPqCapable,
    /// Both ends are N1 nodes but the link came up as Noise: the PQ offer was stripped.
    PqOfferStripped,
    /// TLS failed, or the certificate or binding is invalid.
    HandshakeFailure,
    /// Too many unfinished inbound handshakes from one IP address.
    HandshakeLimit,
}

impl Refusal {
    /// All reasons, for metric export.
    pub const ALL: [Refusal; 6] = [
        Refusal::WrongGenesis,
        Refusal::PinMismatch,
        Refusal::PeerNotPqCapable,
        Refusal::PqOfferStripped,
        Refusal::HandshakeFailure,
        Refusal::HandshakeLimit,
    ];

    /// Metric label.
    pub fn label(&self) -> &'static str {
        match self {
            Refusal::WrongGenesis => "wrong_genesis",
            Refusal::PinMismatch => "pin_mismatch",
            Refusal::PeerNotPqCapable => "peer_not_pq_capable",
            Refusal::PqOfferStripped => "pq_offer_stripped",
            Refusal::HandshakeFailure => "handshake_failure",
            Refusal::HandshakeLimit => "handshake_limit",
        }
    }

    fn index(&self) -> usize {
        Self::ALL.iter().position(|r| r == self).expect("listed")
    }

    /// I/O error kind used to report the refusal through `NegotiationError::IoError` (keeps
    /// `NegotiationError` unchanged, so sc-network's exhaustive match still compiles).
    fn error_kind(&self) -> ErrorKind {
        match self {
            Refusal::HandshakeLimit => ErrorKind::ConnectionRefused,
            Refusal::PqOfferStripped => ErrorKind::ConnectionAborted,
            _ => ErrorKind::PermissionDenied,
        }
    }

    /// Convert into the error returned by the negotiation.
    pub fn into_error(self) -> NegotiationError {
        NegotiationError::IoError(self.error_kind())
    }
}

/// Process-wide counters for Prometheus and logs.
#[derive(Debug, Default)]
pub struct PqStats {
    links: Mutex<HashMap<PeerId, (usize, usize)>>,
    refusals: [AtomicU64; 6],
    opened_pq: AtomicU64,
    opened_noise: AtomicU64,
    pq_retries: AtomicU64,
}

/// Point-in-time copy of [`PqStats`].
#[derive(Debug, Clone, Default)]
pub struct PqStatsSnapshot {
    /// Open links per peer: `(peer, pq links, noise links)`.
    pub peers: Vec<(PeerId, usize, usize)>,
    /// Refusals per reason label.
    pub refusals: Vec<(&'static str, u64)>,
    /// PQ-TLS links opened since start.
    pub opened_pq: u64,
    /// Noise links opened since start.
    pub opened_noise: u64,
    /// Dials retried with PQ-TLS only after a stripped offer was detected.
    pub pq_retries: u64,
}

impl PqStats {
    /// Count a refusal.
    pub fn refused(&self, reason: Refusal) {
        self.refusals[reason.index()].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn link_opened(&self, peer: PeerId, kind: LinkKind) {
        let mut links = self.links.lock();
        let entry = links.entry(peer).or_default();
        match kind {
            LinkKind::Pq => {
                entry.0 += 1;
                self.opened_pq.fetch_add(1, Ordering::Relaxed);
            }
            LinkKind::Noise => {
                entry.1 += 1;
                self.opened_noise.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub(crate) fn link_closed(&self, peer: PeerId, kind: LinkKind) {
        let mut links = self.links.lock();
        if let Some(entry) = links.get_mut(&peer) {
            match kind {
                LinkKind::Pq => entry.0 = entry.0.saturating_sub(1),
                LinkKind::Noise => entry.1 = entry.1.saturating_sub(1),
            }
            if *entry == (0, 0) {
                links.remove(&peer);
            }
        }
    }

    /// Take a snapshot.
    pub fn snapshot(&self) -> PqStatsSnapshot {
        PqStatsSnapshot {
            peers: self.links.lock().iter().map(|(p, (q, n))| (*p, *q, *n)).collect(),
            refusals: Refusal::ALL
                .iter()
                .map(|r| (r.label(), self.refusals[r.index()].load(Ordering::Relaxed)))
                .collect(),
            opened_pq: self.opened_pq.load(Ordering::Relaxed),
            opened_noise: self.opened_noise.load(Ordering::Relaxed),
            pq_retries: self.pq_retries.load(Ordering::Relaxed),
        }
    }

    /// Number of refusals for `reason`.
    pub fn refusals(&self, reason: Refusal) -> u64 {
        self.refusals[reason.index()].load(Ordering::Relaxed)
    }
}

/// N1 settings, given by the node before the network starts.
#[derive(Clone)]
pub struct PqConfig {
    /// `hybrid` or `pq-only`.
    pub mode: PqMode,
    /// Genesis hash of the chain; bound into every certificate.
    pub genesis_hash: [u8; 32],
    /// Directory of [`SEED_FILE`]. `None` gives a throwaway key (tests, `--tmp`).
    pub seed_dir: Option<PathBuf>,
    /// Pinned ML-DSA keys per peer (at most two each, for rotation).
    pub pins: HashMap<PeerId, Vec<KeyPin>>,
    /// Cap on unfinished inbound handshakes per address prefix: an IPv4 address or an IPv6
    /// /64 (IPv4-mapped IPv6 counts as IPv4).
    pub max_pending_handshakes_per_ip: usize,
    /// Cap on all unfinished inbound handshakes together. When it is reached, a newcomer
    /// evicts the oldest unfinished handshake (if at least [`EVICT_AFTER`] old) from the
    /// prefix holding the most slots.
    pub max_pending_handshakes_total: usize,
    /// Cap on unfinished inbound handshakes from one IPv6 /48 (all its /64s together).
    pub max_pending_handshakes_per_ipv6_48: usize,
    /// Limit on a whole inbound PQ handshake (the transport's own limit applies if shorter).
    pub inbound_handshake_timeout: Duration,
    /// Token bucket on inbound handshake starts per prefix: (per second, burst).
    pub handshake_rate_per_prefix: (u32, u32),
    /// Token bucket on all inbound handshake starts: (per second, burst).
    pub handshake_rate_total: (u32, u32),
    /// Addresses of reserved and boot nodes. They skip the prefix cap, the global cap and the
    /// rate limits (up to 32 unfinished handshakes each), so a flood can't lock them out.
    pub exempt_ips: HashSet<IpAddr>,
    /// Counters, shared with the node's metrics.
    pub stats: Arc<PqStats>,
}

impl fmt::Debug for PqConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PqConfig")
            .field("mode", &self.mode)
            .field("genesis_hash", &hex(&self.genesis_hash))
            .field("seed_dir", &self.seed_dir)
            .field("pins", &self.pins.len())
            .field("max_pending_handshakes_per_ip", &self.max_pending_handshakes_per_ip)
            .field("max_pending_handshakes_total", &self.max_pending_handshakes_total)
            .field("max_pending_handshakes_per_ipv6_48", &self.max_pending_handshakes_per_ipv6_48)
            .field("inbound_handshake_timeout", &self.inbound_handshake_timeout)
            .field("handshake_rate_per_prefix", &self.handshake_rate_per_prefix)
            .field("handshake_rate_total", &self.handshake_rate_total)
            .field("exempt_ips", &self.exempt_ips)
            .finish()
    }
}

impl PqConfig {
    /// New config with no pins and the default per-IP cap.
    pub fn new(mode: PqMode, genesis_hash: [u8; 32], seed_dir: Option<PathBuf>) -> Self {
        Self {
            mode,
            genesis_hash,
            seed_dir,
            pins: HashMap::new(),
            max_pending_handshakes_per_ip: DEFAULT_MAX_PENDING_HANDSHAKES_PER_IP,
            max_pending_handshakes_total: DEFAULT_MAX_PENDING_HANDSHAKES_TOTAL,
            max_pending_handshakes_per_ipv6_48: DEFAULT_MAX_PENDING_HANDSHAKES_PER_IPV6_48,
            inbound_handshake_timeout: DEFAULT_INBOUND_HANDSHAKE_TIMEOUT,
            handshake_rate_per_prefix: DEFAULT_HANDSHAKE_RATE_PER_PREFIX,
            handshake_rate_total: DEFAULT_HANDSHAKE_RATE_TOTAL,
            exempt_ips: HashSet::new(),
            stats: Arc::new(PqStats::default()),
        }
    }

    /// Add a pin for `peer`. Refuses a third pin for the same peer.
    pub fn add_pin(&mut self, peer: PeerId, pin: KeyPin) -> Result<(), String> {
        let pins = self.pins.entry(peer).or_default();
        if pins.contains(&pin) {
            return Ok(());
        }
        if pins.len() >= 2 {
            return Err(format!("more than two pins for peer {peer}"));
        }
        pins.push(pin);
        Ok(())
    }

    fn same_settings(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.genesis_hash == other.genesis_hash
            && self.seed_dir == other.seed_dir
            && self.pins == other.pins
            && self.max_pending_handshakes_per_ip == other.max_pending_handshakes_per_ip
            && self.max_pending_handshakes_total == other.max_pending_handshakes_total
            && self.handshake_rate_per_prefix == other.handshake_rate_per_prefix
            && self.handshake_rate_total == other.handshake_rate_total
            && self.exempt_ips == other.exempt_ips
    }

    fn validate(&self) -> Result<(), String> {
        if self.genesis_hash == [0u8; 32] {
            return Err("genesis hash missing".into());
        }
        if self.max_pending_handshakes_per_ip == 0 {
            return Err("per-IP handshake cap must be at least 1".into());
        }
        if self.max_pending_handshakes_total < self.max_pending_handshakes_per_ip {
            return Err("total handshake cap must be at least the per-IP cap".into());
        }
        if self.max_pending_handshakes_per_ipv6_48 < self.max_pending_handshakes_per_ip {
            return Err("per-/48 handshake cap must be at least the per-IP cap".into());
        }
        if self.inbound_handshake_timeout.is_zero() {
            return Err("inbound handshake timeout must be above zero".into());
        }
        for (rate, burst) in [self.handshake_rate_per_prefix, self.handshake_rate_total] {
            if rate == 0 || burst == 0 {
                return Err("handshake rates and bursts must be at least 1".into());
            }
        }
        for (peer, pins) in &self.pins {
            if pins.is_empty() || pins.len() > 2 {
                return Err(format!("peer {peer} must have one or two pins"));
            }
        }
        Ok(())
    }
}

static GLOBAL: OnceLock<Arc<PqConfig>> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Install the process-wide N1 setting. Write-once: a second call with the same settings
/// returns the installed one; a second call with different settings fails (the node stops).
pub fn install(config: PqConfig) -> Result<Arc<PqConfig>, String> {
    config.validate()?;
    let installed = GLOBAL.get_or_init(|| Arc::new(config.clone()));
    if !installed.same_settings(&config) {
        return Err("Silt PQ network setting already installed with different values".into());
    }
    Ok(Arc::clone(installed))
}

/// The installed process-wide setting, if any.
pub fn installed() -> Option<Arc<PqConfig>> {
    GLOBAL.get().cloned()
}

/// True once a TCP transport has started with the process-wide setting. The node checks this
/// after the network is built and refuses to run without it (fail closed).
pub fn is_active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

pub(crate) fn mark_active() {
    ACTIVE.store(true, Ordering::SeqCst);
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parse a 64-character hex pin.
pub fn parse_pin(value: &str) -> Result<KeyPin, String> {
    let value = value.trim();
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("a pin is 64 hex characters (SHA-256 of the DER ML-DSA-65 SPKI)".into());
    }
    let mut pin = [0u8; 32];
    for (i, chunk) in value.as_bytes().chunks(2).enumerate() {
        let s = std::str::from_utf8(chunk).map_err(|_| "invalid pin".to_string())?;
        pin[i] = u8::from_str_radix(s, 16).map_err(|_| "invalid pin".to_string())?;
    }
    Ok(pin)
}

/// Pin of a DER ML-DSA-65 SubjectPublicKeyInfo.
pub fn pin_of_spki(spki_der: &[u8]) -> KeyPin {
    sha256(spki_der)
}

fn other<E: fmt::Display>(error: E) -> io::Error {
    io::Error::other(error.to_string())
}

/// Read the seed file, or create it (mode 0600) if it doesn't exist. Refuses a seed file that
/// is readable or writable by group or others, a symlink, or the wrong length.
pub fn load_or_create_seed(dir: &Path) -> io::Result<Zeroizing<[u8; 32]>> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(SEED_FILE);

    match std::fs::symlink_metadata(&path) {
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => create_seed(dir, &path)?,
        Err(error) => return Err(error),
    }

    let meta = std::fs::symlink_metadata(&path)?;
    if !meta.file_type().is_file() {
        return Err(other(format!("{} must be a regular file", path.display())));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(other(format!(
                "{} has mode {mode:o}; it must be 600 (chmod 600 it, or delete it to make a new \
                 key, which changes this node's pin)",
                path.display()
            )));
        }
    }

    let mut file = std::fs::File::open(&path)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(33));
    Read::by_ref(&mut file).take(33).read_to_end(&mut bytes)?;
    if bytes.len() != 32 {
        return Err(other(format!("{} must hold exactly 32 bytes", path.display())));
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    seed.copy_from_slice(&bytes);
    Ok(seed)
}

fn create_seed(dir: &Path, path: &Path) -> io::Result<()> {
    let mut seed = Zeroizing::new([0u8; 32]);
    rand_bytes(&mut *seed).map_err(other)?;

    let mut staging_seed = [0u8; 8];
    rand_bytes(&mut staging_seed).map_err(other)?;
    let staging = dir.join(format!(".{SEED_FILE}.{}", hex(&staging_seed)));

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&staging)?;
        file.write_all(&*seed)?;
        file.sync_all()?;
        // `hard_link` fails if the target exists, so a concurrent creator wins cleanly.
        match std::fs::hard_link(&staging, path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if let Ok(dir) = std::fs::File::open(dir) {
            let _ = dir.sync_all();
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&staging);
    result
}

/// ML-DSA-65 key from a 32-byte seed.
pub fn key_from_seed(seed: &[u8; 32]) -> io::Result<PKey<Private>> {
    PKey::private_key_from_seed(None, KeyType::ML_DSA_65, None, seed).map_err(other)
}

/// The pin (SHA-256 of the DER SPKI) of the ML-DSA-65 key in `dir`'s seed file. Used by the
/// node's "print my pin" command. Creates the seed file if it doesn't exist yet.
pub fn local_pin(dir: &Path) -> io::Result<KeyPin> {
    let seed = load_or_create_seed(dir)?;
    let key = key_from_seed(&*seed)?;
    Ok(pin_of_spki(&key.public_key_to_der().map_err(other)?))
}

/// Message signed by the Ed25519 key in the binding.
fn binding_message(genesis: &[u8; 32], ed25519_protobuf: &[u8], spki_der: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(BINDING_DOMAIN.len() + 40 + ed25519_protobuf.len() + spki_der.len());
    msg.extend_from_slice(BINDING_DOMAIN);
    msg.push(BINDING_VERSION);
    msg.extend_from_slice(genesis);
    msg.extend_from_slice(&(ed25519_protobuf.len() as u16).to_be_bytes());
    msg.extend_from_slice(ed25519_protobuf);
    msg.extend_from_slice(&(spki_der.len() as u32).to_be_bytes());
    msg.extend_from_slice(spki_der);
    msg
}

/// Binding extension contents.
///
/// `version (1) | genesis (32) | len (2, BE) | Ed25519 key, libp2p protobuf | signature (64)`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Genesis hash the peer bound its key to.
    pub genesis: [u8; 32],
    /// Ed25519 public key, libp2p protobuf encoding.
    pub ed25519_protobuf: Vec<u8>,
    /// Ed25519 signature over [`binding_message`].
    pub signature: Vec<u8>,
}

impl Binding {
    /// Encode.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + 32 + 2 + self.ed25519_protobuf.len() + 64);
        out.push(BINDING_VERSION);
        out.extend_from_slice(&self.genesis);
        out.extend_from_slice(&(self.ed25519_protobuf.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.ed25519_protobuf);
        out.extend_from_slice(&self.signature);
        out
    }

    /// Decode. Strict: exact lengths, no trailing bytes.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&version, rest) = bytes.split_first()?;
        if version != BINDING_VERSION || rest.len() < 34 {
            return None;
        }
        let (genesis, rest) = rest.split_at(32);
        let (len, rest) = rest.split_at(2);
        let len = u16::from_be_bytes([len[0], len[1]]) as usize;
        if len == 0 || len > 64 || rest.len() != len + ED25519_SIG_LEN {
            return None;
        }
        let (key, signature) = rest.split_at(len);
        Some(Self {
            genesis: genesis.try_into().ok()?,
            ed25519_protobuf: key.to_vec(),
            signature: signature.to_vec(),
        })
    }
}

/// Result of checking a peer certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPeer {
    /// PeerId bound in the certificate.
    pub peer: PeerId,
    /// Pin of the certificate's ML-DSA key.
    pub pin: KeyPin,
}

/// Find the binding extension in a DER certificate. Pure parsing: used by the fuzz target.
pub fn extract_binding(cert_der: &[u8]) -> Option<Binding> {
    if cert_der.len() > MAX_CERT_LEN {
        return None;
    }
    let (rest, cert) = x509_parser::parse_x509_certificate(cert_der).ok()?;
    if !rest.is_empty() {
        return None;
    }
    let mut found = None;
    for ext in cert.extensions() {
        if ext.oid.as_bytes() == BINDING_OID_DER {
            if found.is_some() {
                return None; // duplicate extension
            }
            found = Some(ext.value);
        }
    }
    Binding::decode(found?)
}

/// Check a peer certificate (DER) after TLS has proven possession of its key: ML-DSA-65 key,
/// valid self-signature, binding for `genesis` signed by the Ed25519 key, and the pin if
/// `pins` lists the bound peer.
pub fn verify_peer_certificate(
    cert_der: &[u8],
    genesis: &[u8; 32],
    pins: &HashMap<PeerId, Vec<KeyPin>>,
) -> Result<VerifiedPeer, Refusal> {
    if cert_der.len() > MAX_CERT_LEN {
        return Err(Refusal::HandshakeFailure);
    }
    let cert = X509::from_der(cert_der).map_err(|_| Refusal::HandshakeFailure)?;
    let key = cert.public_key().map_err(|_| Refusal::HandshakeFailure)?;
    if !key.is_a(KeyType::ML_DSA_65) || !cert.verify(&key).unwrap_or(false) {
        return Err(Refusal::HandshakeFailure);
    }
    let spki = key.public_key_to_der().map_err(|_| Refusal::HandshakeFailure)?;
    let binding = extract_binding(cert_der).ok_or(Refusal::HandshakeFailure)?;
    if &binding.genesis != genesis {
        return Err(Refusal::WrongGenesis);
    }
    let ed25519 = PublicKey::from_protobuf_encoding(&binding.ed25519_protobuf)
        .map_err(|_| Refusal::HandshakeFailure)?;
    if !ed25519.verify(
        &binding_message(genesis, &binding.ed25519_protobuf, &spki),
        &binding.signature,
    ) {
        return Err(Refusal::HandshakeFailure);
    }
    let peer = PeerId::from_public_key(&ed25519);
    let pin = pin_of_spki(&spki);
    if let Some(expected) = pins.get(&peer) {
        if !expected.contains(&pin) {
            return Err(Refusal::PinMismatch);
        }
    }
    Ok(VerifiedPeer { peer, pin })
}

/// Build the self-signed certificate with the binding extension.
pub fn build_certificate(
    key: &PKey<Private>,
    keypair: &Keypair,
    genesis: &[u8; 32],
    now_unix: i64,
) -> io::Result<X509> {
    let spki = key.public_key_to_der().map_err(other)?;
    let ed25519_protobuf = PublicKey::Ed25519(keypair.public()).to_protobuf_encoding();
    let signature = keypair.sign(&binding_message(genesis, &ed25519_protobuf, &spki));
    let binding = Binding {
        genesis: *genesis,
        ed25519_protobuf,
        signature,
    };
    build_certificate_with_binding(key, &binding.encode(), now_unix)
}

/// Build a self-signed certificate carrying `binding` (raw extension contents) as is. Tests use
/// it to make forged certificates.
pub fn build_certificate_with_binding(
    key: &PKey<Private>,
    binding: &[u8],
    now_unix: i64,
) -> io::Result<X509> {
    let mut name = X509NameBuilder::new().map_err(other)?;
    name.append_entry_by_text("CN", "Silt peer").map_err(other)?;
    let name = name.build();
    let mut leaf = X509::builder().map_err(other)?;
    leaf.set_version(2).map_err(other)?;
    let serial = BigNum::from_u32(1).and_then(|b| b.to_asn1_integer()).map_err(other)?;
    leaf.set_serial_number(&serial).map_err(other)?;
    leaf.set_subject_name(&name).map_err(other)?;
    leaf.set_issuer_name(&name).map_err(other)?;
    leaf.set_pubkey(key).map_err(other)?;
    let not_before = now_unix - NOT_BEFORE_BACKDATE_SECS;
    let not_after = not_before + CERT_LIFETIME_DAYS * 24 * 60 * 60;
    let not_before = Asn1Time::from_unix(not_before as _).map_err(other)?;
    let not_after = Asn1Time::from_unix(not_after as _).map_err(other)?;
    leaf.set_not_before(&not_before).map_err(other)?;
    leaf.set_not_after(&not_after).map_err(other)?;
    let oid = Asn1Object::from_str(BINDING_OID).map_err(other)?;
    let contents = Asn1OctetString::new_from_bytes(binding).map_err(other)?;
    let ext = X509Extension::new_from_der(&oid, false, &contents).map_err(other)?;
    leaf.append_extension(ext).map_err(other)?;
    leaf.sign(key, MessageDigest::null()).map_err(other)?;
    Ok(leaf.build())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `SSL_CTRL_SET_MAX_CERT_LIST`.
const SSL_CTRL_SET_MAX_CERT_LIST: std::os::raw::c_int = 51;

fn build_context(key: &PKey<Private>, cert: &X509) -> io::Result<SslContext> {
    let mut tls = SslContextBuilder::new(SslMethod::tls()).map_err(other)?;
    tls.set_min_proto_version(Some(SslVersion::TLS1_3)).map_err(other)?;
    tls.set_max_proto_version(Some(SslVersion::TLS1_3)).map_err(other)?;
    tls.set_groups_list(TLS_GROUP).map_err(other)?;
    // W7 L-5: 256-bit AEADs only (no AES-128-GCM).
    tls.set_ciphersuites(TLS_CIPHERSUITES).map_err(other)?;
    tls.set_sigalgs_list(TLS_SIGALG).map_err(other)?;
    tls.set_certificate(cert).map_err(other)?;
    tls.set_private_key(key).map_err(other)?;
    tls.check_private_key().map_err(other)?;
    // W7 N1-1: yamux retries a write from a moved buffer (its frame header lives inline in a
    // struct that moves between polls). Without ACCEPT_MOVING_WRITE_BUFFER OpenSSL kills the
    // link with "bad write retry" under send backpressure. ENABLE_PARTIAL_WRITE lets a write
    // return what was sent, as AsyncWrite expects.
    tls.set_mode(SslMode::AUTO_RETRY | SslMode::ACCEPT_MOVING_WRITE_BUFFER | SslMode::ENABLE_PARTIAL_WRITE);
    tls.set_session_cache_mode(SslSessionCacheMode::OFF);
    tls.set_num_tickets(0).map_err(other)?;
    // No certificate compression either way (RFC 8879): nothing to decompress from peers.
    // SSL_OP_NO_TX_CERTIFICATE_COMPRESSION | SSL_OP_NO_RX_CERTIFICATE_COMPRESSION.
    tls.set_options(openssl::ssl::SslOptions::from_bits_retain((1 << 32) | (1 << 33)));
    // Cap the peer's certificate message (the chain must be a single ~5.5 KB leaf).
    // SAFETY: valid context pointer; the control call only stores an integer.
    unsafe {
        openssl_sys::SSL_CTX_ctrl(
            tls.as_ptr(),
            SSL_CTRL_SET_MAX_CERT_LIST,
            MAX_CERT_LEN as _,
            std::ptr::null_mut(),
        );
    }
    tls.set_verify_callback(
        SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT,
        |valid, store| {
            // A single self-signed leaf. Error 18 is X509_V_ERR_DEPTH_ZERO_SELF_SIGNED_CERT;
            // every other error (validity dates included) stays fatal. The binding and pin are
            // checked after the handshake, against the certificate TLS proved the key for.
            store.error_depth() == 0 && (valid || store.error().as_raw() == 18)
        },
    );
    Ok(tls.build())
}

/// Per-transport N1 state.
pub(crate) struct PqState {
    config: Arc<PqConfig>,
    tls: SslContext,
    local_pin: KeyPin,
    /// Peers learned to be PQ-capable, with the time a stripped offer was last seen.
    known_pq: Mutex<HashMap<PeerId, Instant>>,
    /// Dials that saw a stripped offer, waiting for the transport to decide on a redial.
    retry: Mutex<HashMap<ConnectionId, Option<PeerId>>>,
    /// Last PQ-only redial per peer (rate limit).
    last_retry: Mutex<HashMap<Option<PeerId>, Instant>>,
    force_pq: Mutex<HashSet<ConnectionId>>,
    strip_retry_interval: Duration,
    strip_hint_hold: Duration,
    limits: Mutex<HandshakeLimits>,
}

impl fmt::Debug for PqState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PqState")
            .field("config", &self.config)
            .field("local_pin", &hex(&self.local_pin))
            .finish()
    }
}

impl PqState {
    /// Load or create the ML-DSA key and build the TLS context.
    pub(crate) fn new(config: Arc<PqConfig>, keypair: &Keypair) -> io::Result<Self> {
        Self::new_at(config, keypair, now_unix())
    }

    /// [`Self::new`] with the certificate dated from `now_unix` (clock-skew tests).
    pub(crate) fn new_at(
        config: Arc<PqConfig>,
        keypair: &Keypair,
        now_unix: i64,
    ) -> io::Result<Self> {
        config.validate().map_err(other)?;
        let openssl = check_openssl_version()?;
        tracing::info!(target: LOG_TARGET, %openssl, "OpenSSL for post-quantum node links");
        let key = match &config.seed_dir {
            Some(dir) => key_from_seed(&*load_or_create_seed(dir)?)?,
            None => {
                let mut seed = Zeroizing::new([0u8; 32]);
                rand_bytes(&mut *seed).map_err(other)?;
                key_from_seed(&*seed)?
            }
        };
        let cert = build_certificate(&key, keypair, &config.genesis_hash, now_unix)?;
        let local_pin = pin_of_spki(&key.public_key_to_der().map_err(other)?);
        let tls = build_context(&key, &cert)?;
        tracing::info!(
            target: LOG_TARGET,
            mode = %config.mode,
            pin = %hex(&local_pin),
            pinned_peers = config.pins.len(),
            "post-quantum encryption between upgraded nodes enabled (TLS 1.3, {TLS_GROUP}, {TLS_SIGALG})",
        );
        let limits = Mutex::new(HandshakeLimits::new(&config));
        Ok(Self {
            config,
            tls,
            local_pin,
            known_pq: Mutex::new(HashMap::new()),
            retry: Mutex::new(HashMap::new()),
            last_retry: Mutex::new(HashMap::new()),
            force_pq: Mutex::new(HashSet::new()),
            strip_retry_interval: STRIP_RETRY_INTERVAL,
            strip_hint_hold: STRIP_HINT_HOLD,
            limits,
        })
    }

    pub(crate) fn stats(&self) -> &PqStats {
        &self.config.stats
    }

    pub(crate) fn stats_arc(&self) -> Arc<PqStats> {
        Arc::clone(&self.config.stats)
    }

    /// Pin of the local ML-DSA key.
    pub(crate) fn local_pin(&self) -> KeyPin {
        self.local_pin
    }

    /// Must the link with `peer` use PQ-TLS? True in pq-only mode and for pinned peers. This
    /// is policy, so it never changes at run time.
    pub(crate) fn requires_pq(&self, peer: Option<&PeerId>) -> bool {
        if self.config.mode == PqMode::PqOnly {
            return true;
        }
        peer.is_some_and(|peer| self.config.pins.contains_key(peer))
    }

    /// A PQ-only offer to `peer` was refused at multistream (the remote said it doesn't speak
    /// PQ-TLS). For a peer that was only *remembered* as PQ-capable, forget it so the next dial
    /// offers Noise too (the node may have rolled back). Safe: if an attacker forged the
    /// refusal, the authenticated Noise flag still catches the downgrade on the next dial.
    pub(crate) fn pq_offer_refused(&self, peer: Option<&PeerId>) {
        self.stats().refused(Refusal::PeerNotPqCapable);
        if let Some(peer) = peer {
            if !self.requires_pq(Some(peer)) {
                let mut known = self.known_pq.lock();
                // Keep the hint while a recent strip was seen (no strip/forget loop).
                if known.get(peer).is_some_and(|seen| seen.elapsed() >= self.strip_hint_hold) {
                    known.remove(peer);
                }
            }
        }
    }

    /// Security protocols offered when dialing `peer` on `connection_id`.
    pub(crate) fn dial_protocols(
        &self,
        connection_id: ConnectionId,
        peer: Option<&PeerId>,
    ) -> Vec<&'static str> {
        let forced = self.force_pq.lock().remove(&connection_id);
        let known = peer.is_some_and(|peer| self.known_pq.lock().contains_key(peer));
        if forced || known || self.requires_pq(peer) {
            vec![PQ_PROTOCOL]
        } else {
            vec![PQ_PROTOCOL, NOISE_PROTOCOL]
        }
    }

    /// Security protocols accepted from dialers.
    pub(crate) fn listen_protocols(&self) -> Vec<&'static str> {
        match self.config.mode {
            PqMode::PqOnly => vec![PQ_PROTOCOL],
            PqMode::Hybrid => vec![PQ_PROTOCOL, NOISE_PROTOCOL],
        }
    }

    fn remember_pq(&self, peer: PeerId) {
        let mut known = self.known_pq.lock();
        if known.len() >= MAX_KNOWN_PQ_PEERS && !known.contains_key(&peer) {
            known.clear();
        }
        known.insert(peer, Instant::now());
    }

    /// Check a finished Noise link. `remote_pq_capable` is the authenticated flag from the
    /// peer's Noise payload.
    pub(crate) fn check_noise_link(
        &self,
        role: Role,
        connection_id: ConnectionId,
        peer: &PeerId,
        remote_pq_capable: bool,
    ) -> Result<(), NegotiationError> {
        // PQ-only never offers or accepts Noise, so this is unreachable; refuse anyway, with no
        // redial and no hint bookkeeping, so no code path can carry a PQ-only node over Noise.
        if self.config.mode == PqMode::PqOnly {
            self.stats().refused(Refusal::PeerNotPqCapable);
            return Err(Refusal::PeerNotPqCapable.into_error());
        }
        if remote_pq_capable {
            // Both ends speak PQ-TLS, yet the link is Noise: the offer was stripped.
            self.remember_pq(*peer);
            self.stats().refused(Refusal::PqOfferStripped);
            if matches!(role, Role::Dialer) {
                self.retry.lock().insert(connection_id, Some(*peer));
            }
            tracing::warn!(
                target: LOG_TARGET,
                ?peer,
                ?role,
                "PQ offer stripped: both nodes are PQ-capable but the link came up as Noise; \
                 closing it (the dialer retries with PQ-TLS only)",
            );
            return Err(Refusal::PqOfferStripped.into_error());
        }
        // The peer authenticated itself as not PQ-capable (e.g. rolled back to an older
        // release): stop offering it PQ-TLS only.
        self.known_pq.lock().remove(peer);
        if self.requires_pq(Some(peer)) {
            self.stats().refused(Refusal::PeerNotPqCapable);
            tracing::warn!(
                target: LOG_TARGET,
                ?peer,
                ?role,
                mode = %self.config.mode,
                "refusing a Noise link: this peer must use PQ-TLS (pq-only mode or pinned)",
            );
            return Err(Refusal::PeerNotPqCapable.into_error());
        }
        Ok(())
    }

    /// Did `connection_id` fail because a stripped PQ offer was detected? Clears the mark and,
    /// if so, makes the next negotiation on `connection_id` offer PQ-TLS only.
    pub(crate) fn take_retry(&self, connection_id: ConnectionId) -> bool {
        let Some(peer) = self.retry.lock().remove(&connection_id) else {
            return false;
        };
        // Rate limit: at most one PQ-only redial per peer per `strip_retry_interval`.
        {
            let mut last = self.last_retry.lock();
            if last.get(&peer).is_some_and(|at| at.elapsed() < self.strip_retry_interval) {
                tracing::debug!(target: LOG_TARGET, ?peer, "PQ-only redial rate-limited");
                return false;
            }
            if last.len() >= MAX_KNOWN_PQ_PEERS {
                let interval = self.strip_retry_interval;
                last.retain(|_, at| at.elapsed() < interval);
            }
            last.insert(peer, Instant::now());
        }
        self.force_pq.lock().insert(connection_id);
        self.stats().pq_retries.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Test hook: shorten or lengthen the strip timers.
    #[cfg(test)]
    pub(crate) fn set_strip_timers(&mut self, retry_interval: Duration, hint_hold: Duration) {
        self.strip_retry_interval = retry_interval;
        self.strip_hint_hold = hint_hold;
    }

    /// Forget a forced PQ-only mark that wasn't used (the retry dial failed early).
    pub(crate) fn clear_forced(&self, connection_id: ConnectionId) {
        self.force_pq.lock().remove(&connection_id);
    }

    /// Reserve a slot for an unfinished inbound handshake from `ip` (W7 N1-2): per-prefix cap
    /// (IPv4 address or IPv6 /64), global cap, and token buckets on handshake starts, per
    /// prefix and global. Reserved and boot node addresses are exempt (up to their own cap).
    pub(crate) fn reserve_inbound(self: &Arc<Self>, ip: IpAddr) -> Option<InboundSlot> {
        let ip = ip.to_canonical();
        let exempt = self.config.exempt_ips.contains(&ip);
        let key = prefix_key(ip);
        let mut limits = self.limits.lock();
        let now = Instant::now();
        match limits.admit_evicting(&self.config, key, exempt, now) {
            Ok((id, registration, evicted)) => {
                drop(limits);
                if let Some(victim) = evicted {
                    tracing::debug!(
                        target: LOG_TARGET,
                        %ip,
                        prefix = %victim,
                        "all handshake slots taken: evicted the oldest unfinished handshake \
                         of the busiest prefix",
                    );
                }
                Some(InboundSlot {
                    state: Arc::clone(self),
                    key,
                    exempt,
                    id,
                    registration: Some(registration),
                })
            }
            Err(why) => {
                let report = limits.note_refusal(Instant::now());
                drop(limits);
                self.stats().refused(Refusal::HandshakeLimit);
                if let Some(count) = report {
                    // At most one line per 10 s (W7 L-1, N1-7).
                    tracing::warn!(
                        target: LOG_TARGET,
                        %ip,
                        why,
                        refused_in_last_10s = count,
                        "refusing inbound handshakes: limit reached (a flood, or many peers \
                         behind one address: don't put the p2p port behind a proxy)",
                    );
                }
                None
            }
        }
    }

    /// Limit on a whole inbound PQ handshake (W7 N1-2b).
    pub(crate) fn inbound_handshake_timeout(&self) -> Duration {
        self.config.inbound_handshake_timeout
    }

    /// Unfinished non-exempt inbound handshakes holding a slot (tests).
    #[cfg(test)]
    pub(crate) fn pending_handshakes(&self) -> usize {
        self.limits.lock().pending()
    }

    /// TLS 1.3 handshake on a raw TCP stream, then certificate, binding and pin checks.
    pub(crate) async fn tls_handshake(
        &self,
        tcp: TcpStream,
        role: Role,
        dialed_peer: Option<&PeerId>,
    ) -> Result<(SslStream<TcpStream>, PeerId), NegotiationError> {
        let remote = tcp.peer_addr().ok();
        let fail = |reason: Refusal| {
            self.stats().refused(reason);
            reason.into_error()
        };
        let ssl = Ssl::new(&self.tls).map_err(|_| fail(Refusal::HandshakeFailure))?;
        let mut stream = SslStream::new(ssl, tcp).map_err(|_| fail(Refusal::HandshakeFailure))?;
        let result = match role {
            Role::Dialer => StdPin::new(&mut stream).connect().await,
            Role::Listener => StdPin::new(&mut stream).accept().await,
        };
        if let Err(error) = result {
            tracing::debug!(target: LOG_TARGET, ?role, ?remote, %error, "PQ-TLS handshake failed");
            return Err(fail(Refusal::HandshakeFailure));
        }
        let group = negotiated_group(&stream);
        if group.as_deref() != Some(TLS_GROUP) {
            tracing::warn!(target: LOG_TARGET, ?group, "unexpected TLS group");
            return Err(fail(Refusal::HandshakeFailure));
        }
        let der = stream
            .ssl()
            .peer_certificate()
            .and_then(|cert| cert.to_der().ok())
            .ok_or_else(|| fail(Refusal::HandshakeFailure))?;
        let verified = verify_peer_certificate(&der, &self.config.genesis_hash, &self.config.pins)
            .map_err(|reason| {
                tracing::warn!(
                    target: LOG_TARGET,
                    ?role,
                    ?remote,
                    reason = reason.label(),
                    "PQ-TLS peer refused",
                );
                fail(reason)
            })?;
        if let Some(dialed) = dialed_peer {
            if dialed != &verified.peer {
                tracing::debug!(target: LOG_TARGET, ?dialed, peer = ?verified.peer, "peer id mismatch");
                return Err(NegotiationError::PeerIdMismatch(*dialed, verified.peer));
            }
        }
        tracing::debug!(
            target: LOG_TARGET,
            peer = ?verified.peer,
            ?role,
            group = TLS_GROUP,
            pin = %hex(&verified.pin),
            "PQ-TLS link established",
        );
        Ok((stream, verified.peer))
    }
}

/// Name of the key exchange group TLS negotiated.
fn negotiated_group(stream: &SslStream<TcpStream>) -> Option<String> {
    use foreign_types::ForeignTypeRef;
    // SAFETY: the SSL pointer is valid for the stream's lifetime; the returned name is a
    // static string owned by OpenSSL (or null).
    unsafe {
        let name = openssl_sys::SSL_get0_group_name(stream.ssl().as_ptr());
        if name.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr(name).to_str().ok().map(str::to_owned)
    }
}

/// Slot of an unfinished inbound handshake; released on drop.
pub(crate) struct InboundSlot {
    state: Arc<PqState>,
    key: IpAddr,
    exempt: bool,
    id: u64,
    registration: Option<AbortRegistration>,
}

impl InboundSlot {
    /// Registration that aborts this handshake if a newcomer evicts it (W7 N1-2b).
    pub(crate) fn take_registration(&mut self) -> Option<AbortRegistration> {
        self.registration.take()
    }
}

impl fmt::Debug for InboundSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboundSlot").field("prefix", &self.key).field("exempt", &self.exempt).finish()
    }
}

impl Drop for InboundSlot {
    fn drop(&mut self) {
        self.state.limits.lock().finish(self.key, self.exempt, self.id);
    }
}

/// The IPv6 /48 of a prefix key, or `None` for IPv4 (W7 N1-2b).
fn slash_48(key: IpAddr) -> Option<IpAddr> {
    match key {
        IpAddr::V4(_) => None,
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[6..].fill(0);
            Some(IpAddr::V6(std::net::Ipv6Addr::from(octets)))
        }
    }
}

/// The address prefix handshake limits count by: the IPv4 address, or the IPv6 /64.
pub fn prefix_key(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let mut octets = v6.octets();
            octets[8..].fill(0);
            IpAddr::V6(std::net::Ipv6Addr::from(octets))
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn full(burst: u32, now: Instant) -> Self {
        Self { tokens: burst as f64, at: now }
    }

    fn refill(&mut self, (rate, burst): (u32, u32), now: Instant) {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f64();
        self.tokens = (self.tokens + elapsed * rate as f64).min(burst as f64);
        self.at = now;
    }

    fn is_full(&self, (_, burst): (u32, u32)) -> bool {
        self.tokens >= burst as f64
    }
}

/// Refusal reason when every non-exempt slot is taken.
const GLOBAL_CAP: &str = "global cap on unfinished handshakes";

/// Counters behind [`PqState::reserve_inbound`].
#[derive(Debug)]
pub(crate) struct HandshakeLimits {
    /// Unfinished handshakes and the start bucket, per prefix.
    prefixes: HashMap<IpAddr, (usize, Bucket)>,
    /// Unfinished non-exempt handshakes.
    total: usize,
    global: Bucket,
    /// Unfinished handshakes per exempt address.
    exempt: HashMap<IpAddr, usize>,
    /// Refusals since the last warning, and when it was logged.
    refused: u64,
    last_warning: Option<Instant>,
    /// Unfinished handshakes per IPv6 /48 (W7 N1-2b).
    slash48: HashMap<IpAddr, usize>,
    /// Live non-exempt slots per prefix, oldest first: id, start, abort handle (eviction).
    live: HashMap<IpAddr, VecDeque<(u64, Instant, AbortHandle)>>,
    next_id: u64,
}

impl HandshakeLimits {
    fn new(config: &PqConfig) -> Self {
        Self {
            prefixes: HashMap::new(),
            total: 0,
            global: Bucket::full(config.handshake_rate_total.1, Instant::now()),
            exempt: HashMap::new(),
            refused: 0,
            last_warning: None,
            slash48: HashMap::new(),
            live: HashMap::new(),
            next_id: 0,
        }
    }

    /// [`Self::admit`] for a real slot (W7 N1-2b): when only the global cap stands in the way,
    /// evict the oldest unfinished handshake at least [`EVICT_AFTER`] old from the prefix
    /// holding the most slots, then admit. Returns the slot id, its abort registration and the
    /// evicted prefix, if any.
    fn admit_evicting(
        &mut self,
        config: &PqConfig,
        key: IpAddr,
        exempt: bool,
        now: Instant,
    ) -> Result<(u64, AbortRegistration, Option<IpAddr>), &'static str> {
        let mut evicted = None;
        let mut refused = self.admit(config, key, exempt, now);
        if refused == Some(GLOBAL_CAP) && self.would_admit_below_cap(config, key, now) {
            if let Some(victim) = self.evict_oldest(now) {
                evicted = Some(victim);
                refused = self.admit(config, key, exempt, now);
            }
        }
        if let Some(why) = refused {
            return Err(why);
        }
        let id = self.next_id;
        self.next_id += 1;
        let (handle, registration) = AbortHandle::new_pair();
        if !exempt {
            self.live.entry(key).or_default().push_back((id, now, handle));
        }
        Ok((id, registration, evicted))
    }

    /// Would `key` pass every non-exempt check other than the global cap? (No state change.)
    fn would_admit_below_cap(&mut self, config: &PqConfig, key: IpAddr, now: Instant) -> bool {
        let mut global = self.global;
        global.refill(config.handshake_rate_total, now);
        if global.tokens < 1.0 {
            return false;
        }
        if let Some(slash48) = slash_48(key) {
            if self.slash48.get(&slash48).copied().unwrap_or(0)
                >= config.max_pending_handshakes_per_ipv6_48
            {
                return false;
            }
        }
        match self.prefixes.get(&key) {
            None => self.prefixes.len() < MAX_TRACKED_PREFIXES,
            Some((count, bucket)) => {
                let mut bucket = *bucket;
                bucket.refill(config.handshake_rate_per_prefix, now);
                *count < config.max_pending_handshakes_per_ip && bucket.tokens >= 1.0
            }
        }
    }

    /// Abort the oldest unfinished handshake at least [`EVICT_AFTER`] old in the prefix holding
    /// the most slots; free its slot. Returns that prefix.
    fn evict_oldest(&mut self, now: Instant) -> Option<IpAddr> {
        let victim = self
            .live
            .iter()
            .filter(|(_, slots)| {
                slots.front().is_some_and(|(_, at, _)| now.saturating_duration_since(*at) >= EVICT_AFTER)
            })
            .max_by_key(|(_, slots)| slots.len())
            .map(|(key, _)| *key)?;
        let slots = self.live.get_mut(&victim)?;
        let (_, _, handle) = slots.pop_front()?;
        if slots.is_empty() {
            self.live.remove(&victim);
        }
        handle.abort();
        self.release(victim, false);
        Some(victim)
    }

    /// A slot's handshake is over (or was dropped). A no-op for an evicted slot, which was
    /// already released.
    fn finish(&mut self, key: IpAddr, exempt: bool, id: u64) {
        if exempt {
            self.release(key, true);
            return;
        }
        let Some(slots) = self.live.get_mut(&key) else { return };
        let Some(position) = slots.iter().position(|(slot, _, _)| *slot == id) else { return };
        slots.remove(position);
        if slots.is_empty() {
            self.live.remove(&key);
        }
        self.release(key, false);
    }

    /// Admit a handshake start, or say why not.
    fn admit(
        &mut self,
        config: &PqConfig,
        key: IpAddr,
        exempt: bool,
        now: Instant,
    ) -> Option<&'static str> {
        if exempt {
            let count = self.exempt.entry(key).or_insert(0);
            if *count >= EXEMPT_MAX_PENDING_PER_ADDRESS {
                return Some("exempt address cap");
            }
            *count += 1;
            return None;
        }
        if self.total >= config.max_pending_handshakes_total {
            return Some(GLOBAL_CAP);
        }
        self.global.refill(config.handshake_rate_total, now);
        if self.global.tokens < 1.0 {
            return Some("global handshake rate");
        }
        if !self.prefixes.contains_key(&key) && self.prefixes.len() >= MAX_TRACKED_PREFIXES {
            let rate = config.handshake_rate_per_prefix;
            self.prefixes.retain(|_, (count, bucket)| {
                bucket.refill(rate, now);
                *count > 0 || !bucket.is_full(rate)
            });
            if self.prefixes.len() >= MAX_TRACKED_PREFIXES {
                return Some("too many address prefixes in flight");
            }
        }
        let (count, bucket) = self
            .prefixes
            .entry(key)
            .or_insert((0, Bucket::full(config.handshake_rate_per_prefix.1, now)));
        if *count >= config.max_pending_handshakes_per_ip {
            return Some("per-address cap on unfinished handshakes");
        }
        let slash48 = slash_48(key);
        if let Some(slash48) = slash48 {
            if self.slash48.get(&slash48).copied().unwrap_or(0)
                >= config.max_pending_handshakes_per_ipv6_48
            {
                return Some("per-/48 cap on unfinished handshakes");
            }
        }
        bucket.refill(config.handshake_rate_per_prefix, now);
        if bucket.tokens < 1.0 {
            return Some("per-address handshake rate");
        }
        bucket.tokens -= 1.0;
        self.global.tokens -= 1.0;
        *count += 1;
        self.total += 1;
        if let Some(slash48) = slash48 {
            *self.slash48.entry(slash48).or_insert(0) += 1;
        }
        None
    }

    fn release(&mut self, key: IpAddr, exempt: bool) {
        if exempt {
            if let Some(count) = self.exempt.get_mut(&key) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.exempt.remove(&key);
                }
            }
            return;
        }
        self.total = self.total.saturating_sub(1);
        if let Some((count, _)) = self.prefixes.get_mut(&key) {
            *count = count.saturating_sub(1);
        }
        if let Some(slash48) = slash_48(key) {
            if let Some(count) = self.slash48.get_mut(&slash48) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.slash48.remove(&slash48);
                }
            }
        }
    }

    /// Count a refusal; returns the count to log if a warning is due (one per 10 s).
    fn note_refusal(&mut self, now: Instant) -> Option<u64> {
        self.refused += 1;
        if self.last_warning.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(10)) {
            return None;
        }
        self.last_warning = Some(now);
        Some(std::mem::take(&mut self.refused))
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> usize {
        self.total
    }
}

#[cfg(test)]
mod tests;
