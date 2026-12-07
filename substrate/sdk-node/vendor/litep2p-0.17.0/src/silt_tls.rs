//! Silt authenticates TCP peers by the hash of their ML-DSA public key.
use crate::{config::Role, PeerId};
use openssl::{
    asn1::Asn1Time,
    hash::MessageDigest,
    pkey::{KeyType, PKey, Private},
    rand::rand_bytes,
    ssl::{
        Ssl, SslContext, SslContextBuilder, SslMethod, SslSessionCacheMode, SslVerifyMode,
        SslVersion,
    },
    x509::{X509NameBuilder, X509},
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    pin::Pin,
    sync::OnceLock,
};
use tokio::net::TcpStream;
use tokio_openssl::SslStream;
use zeroize::Zeroizing;

pub(crate) struct Identity {
    pub(crate) peer: PeerId,
    tls: SslContext,
}
static IDENTITY: OnceLock<Identity> = OnceLock::new();

pub(crate) fn identity() -> io::Result<&'static Identity> {
    IDENTITY
        .get()
        .ok_or_else(|| io::Error::other("Silt transport identity unavailable"))
}

fn load_key(dir: Option<&Path>) -> io::Result<PKey<Private>> {
    let mut seed = Zeroizing::new([0u8; 32]);
    rand_bytes(&mut *seed)?;
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
        let path = dir.join("peer-ml-dsa-65.seed");
        if !path.try_exists()? {
            let mut staging = tempfile::NamedTempFile::new_in(dir)?;
            staging.write_all(&*seed)?;
            staging.as_file().sync_all()?;
            match staging.persist_noclobber(&path) {
                Ok(_) => fs::File::open(dir)?.sync_all()?,
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.error),
            }
        }
        let bytes = Zeroizing::new(fs::read(path)?);
        if bytes.len() != seed.len() {
            return Err(io::Error::other("invalid networking seed"));
        }
        seed.copy_from_slice(&bytes);
    }
    Ok(PKey::private_key_from_seed(
        None,
        KeyType::ML_DSA_65,
        None,
        &*seed,
    )?)
}

/// Called before the SDK registers discovery and starts its TCP listeners.
pub fn initialize(dir: Option<&Path>) -> io::Result<PeerId> {
    let key = load_key(dir)?;
    let peer = PeerId::from_public_key_protobuf(&key.public_key_to_der()?);
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_text("CN", "Silt peer")?;
    let name = name.build();
    let mut leaf = X509::builder()?;
    leaf.set_version(2)?;
    let serial = openssl::bn::BigNum::from_u32(1)?.to_asn1_integer()?;
    leaf.set_serial_number(&serial)?;
    leaf.set_subject_name(&name)?;
    leaf.set_issuer_name(&name)?;
    leaf.set_pubkey(&key)?;
    leaf.set_not_before(Asn1Time::days_from_now(0)?.as_ref())?;
    leaf.set_not_after(Asn1Time::days_from_now(3650)?.as_ref())?;
    leaf.sign(&key, MessageDigest::null())?;
    let mut tls = SslContextBuilder::new(SslMethod::tls())?;
    tls.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    tls.set_max_proto_version(Some(SslVersion::TLS1_3))?;
    tls.set_groups_list("X25519MLKEM768")?;
    tls.set_sigalgs_list("mldsa65")?;
    tls.set_certificate(&leaf.build())?;
    tls.set_private_key(&key)?;
    tls.check_private_key()?;
    tls.set_session_cache_mode(SslSessionCacheMode::OFF);
    tls.set_num_tickets(0)?;
    tls.set_verify_callback(
        SslVerifyMode::PEER | SslVerifyMode::FAIL_IF_NO_PEER_CERT,
        |valid, store| {
            // Open membership. TLS CertificateVerify proves possession; the caller
            // checks the derived peer ID against the requested multiaddress.
            store.error_depth() == 0 && (valid || store.error().as_raw() == 18)
        },
    );
    IDENTITY
        .set(Identity {
            peer,
            tls: tls.build(),
        })
        .map_err(|_| io::Error::other("duplicate Silt networking initialization"))?;
    Ok(peer)
}

pub(crate) async fn connect(
    socket: TcpStream,
    role: Role,
) -> io::Result<(SslStream<TcpStream>, PeerId)> {
    let remote = socket.peer_addr()?;
    let ssl = Ssl::new(&identity()?.tls)?;
    let mut stream = SslStream::new(ssl, socket)?;
    match role {
        Role::Dialer => Pin::new(&mut stream).connect().await,
        Role::Listener => Pin::new(&mut stream).accept().await,
    }
    .map_err(|err| {
        tracing::debug!(target: "silt_peer_tls", ?role, %remote, %err, "TLS peer rejected");
        io::Error::other(err)
    })?;
    let cert = stream
        .ssl()
        .peer_certificate()
        .ok_or_else(|| io::Error::other("missing peer certificate"))?;
    let key = cert.public_key()?;
    if !key.is_a(KeyType::ML_DSA_65) || !cert.verify(&key)? {
        return Err(io::Error::other(
            "invalid self-signed ML-DSA peer certificate",
        ));
    }
    let peer = PeerId::from_public_key_protobuf(&key.public_key_to_der()?);
    Ok((stream, peer))
}
