// Silt N1, W7 N1-1: bulk transfer over PQ-TLS through the whole litep2p stack (yamux), on a
// multi-thread runtime, with slow readers: 4 substreams x 32 MiB in each direction (128 MiB
// each way). Before SSL_MODE_ACCEPT_MOVING_WRITE_BUFFER this could end in "bad write retry".

use litep2p::{
    codec::ProtocolCodec,
    config::ConfigBuilder,
    crypto::ed25519::Keypair,
    protocol::{TransportEvent, TransportService, UserProtocol},
    silt_pq::{PqConfig, PqMode, PqStats},
    transport::tcp::config::Config as TcpConfig,
    types::protocol::ProtocolName,
    Litep2p, PeerId,
};

use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use std::{sync::Arc, time::Duration};

const GENESIS: [u8; 32] = [0x51; 32];
const STREAMS: usize = 4;
const PER_STREAM: usize = 32 * 1024 * 1024;

struct Bulk {
    open_to: Option<PeerId>,
    done: tokio::sync::mpsc::Sender<Result<usize, String>>,
}

fn byte(offset: usize, seed: u8) -> u8 {
    (offset as u8).wrapping_mul(31) ^ seed ^ ((offset >> 8) as u8)
}

#[async_trait::async_trait]
impl UserProtocol for Bulk {
    fn protocol(&self) -> ProtocolName {
        ProtocolName::from("/silt/bulk-test/1")
    }

    fn codec(&self) -> ProtocolCodec {
        ProtocolCodec::Unspecified
    }

    async fn run(self: Box<Self>, mut service: TransportService) -> litep2p::Result<()> {
        let mut seed = 0u8;
        while let Some(event) = service.next().await {
            match event {
                TransportEvent::ConnectionEstablished { peer, .. } if Some(peer) == self.open_to => {
                    for _ in 0..STREAMS {
                        service.open_substream(peer).expect("open substream");
                    }
                }
                TransportEvent::SubstreamOpened { substream, .. } => {
                    seed = seed.wrapping_add(1);
                    let done = self.done.clone();
                    tokio::spawn(async move {
                        let (mut r, mut w) = tokio::io::split(substream);
                        // Each side writes its stream tagged by the first byte it sends.
                        let writer = async move {
                            w.write_all(&[seed]).await?;
                            let mut sent = 0;
                            let mut chunk = vec![0u8; 61 * 1024];
                            while sent < PER_STREAM {
                                let n = chunk.len().min(PER_STREAM - sent);
                                for (i, b) in chunk[..n].iter_mut().enumerate() {
                                    *b = byte(sent + i, seed);
                                }
                                w.write_all(&chunk[..n]).await?;
                                sent += n;
                            }
                            w.flush().await?;
                            Ok::<_, std::io::Error>(w)
                        };
                        let reader = async move {
                            let mut tag = [0u8; 1];
                            r.read_exact(&mut tag).await?;
                            let mut got = 0;
                            let mut buf = vec![0u8; 16 * 1024];
                            while got < PER_STREAM {
                                let n = r.read(&mut buf).await?;
                                if n == 0 {
                                    return Err(std::io::Error::other(format!("closed at {got}")));
                                }
                                for (i, b) in buf[..n].iter().enumerate() {
                                    if *b != byte(got + i, tag[0]) {
                                        return Err(std::io::Error::other(format!("corrupt at {}", got + i)));
                                    }
                                }
                                got += n;
                                if got % (1024 * 1024) < n {
                                    // a slow reader: backpressure all the way to the sender
                                    tokio::time::sleep(Duration::from_millis(3)).await;
                                }
                            }
                            Ok::<_, std::io::Error>(got)
                        };
                        let result = tokio::try_join!(writer, reader)
                            .map(|(_w, got)| got)
                            .map_err(|e| e.to_string());
                        let _ = done.send(result).await;
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn node(
    open_to: Option<PeerId>,
    keypair: Keypair,
    done: tokio::sync::mpsc::Sender<Result<usize, String>>,
) -> (Litep2p, Arc<PqStats>) {
    let pq = PqConfig::new(PqMode::PqOnly, GENESIS, None);
    let stats = Arc::clone(&pq.stats);
    let litep2p = Litep2p::new(
        ConfigBuilder::new()
            .with_keypair(keypair)
            .with_tcp(TcpConfig {
                listen_addresses: vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
                silt_pq: Some(Arc::new(pq)),
                ..Default::default()
            })
            .with_user_protocol(Box::new(Bulk { open_to, done }))
            .build(),
    )
    .unwrap();
    (litep2p, stats)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bulk_transfer_both_ways_over_pq_tls_yamux() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();
    let (done_tx, mut done_rx) = tokio::sync::mpsc::channel(16);
    let b_key = Keypair::generate();
    let b_peer = PeerId::from_public_key(&litep2p::crypto::PublicKey::Ed25519(b_key.public()));
    let (mut b, b_stats) = node(None, b_key, done_tx.clone());
    let (mut a, a_stats) = node(Some(b_peer), Keypair::generate(), done_tx);
    let address = b.listen_addresses().next().unwrap().clone();
    a.dial_address(address).await.unwrap();
    tokio::spawn(async move { while a.next_event().await.is_some() {} });
    tokio::spawn(async move { while b.next_event().await.is_some() {} });

    let mut finished = 0;
    let deadline = tokio::time::sleep(Duration::from_secs(300));
    tokio::pin!(deadline);
    while finished < 2 * STREAMS {
        tokio::select! {
            result = done_rx.recv() => {
                let got = result.expect("channel").expect("substream transfer failed");
                assert_eq!(got, PER_STREAM);
                finished += 1;
            }
            _ = &mut deadline => panic!("bulk transfer timed out after {finished} substreams"),
        }
    }
    assert_eq!(a_stats.snapshot().opened_pq, 1);
    assert_eq!(b_stats.snapshot().opened_pq, 1);
    assert_eq!(a_stats.snapshot().opened_noise + b_stats.snapshot().opened_noise, 0);
}
