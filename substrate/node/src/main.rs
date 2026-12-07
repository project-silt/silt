mod agreement;
mod chain;
mod http;
mod launch_manifest;
mod peers;
mod recovery;
mod rpc;
mod snapshot_cli;
mod sync;
mod transactions;
mod wallet;
use chain::{Chain, Result};
use codec::DecodeAll;
use serde_json::{json, Value};
use silt_consensus::{Account, Proposal, Signer};
use silt_runtime::{Action, Genesis};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

struct Node {
    chain: Chain,
    signer: Option<Signer>,
    mining: bool,
    mining_in_progress: bool,
    guard_elections: bool,
    paused: bool,
    last_block: Instant,
    proposal_interval: Duration,
    checkpoint_started: Option<agreement::BallotClock>,
    pending_checkpoint_reads: BTreeSet<http::Peer>,
}
type Shared = Arc<Mutex<Node>>;
fn lock(shared: &Shared) -> MutexGuard<'_, Node> {
    shared.lock().expect("node state lock")
}
fn account(s: &str) -> Result<Account> {
    let mut a = [0; 32];
    hex::decode_to_slice(s, &mut a)
        .map_err(|_| "expected a 32-byte hexadecimal account or hash")?;
    Ok(a)
}

fn route(
    shared: &Shared,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    secret: Option<&str>,
    body: &[u8],
) -> Result<Value> {
    let parts: Vec<_> = path.trim_matches('/').split('/').collect();
    if method == "POST" && parts.as_slice() == ["mine-once"] {
        if !secret.is_some_and(|token| bearer == Some(token)) {
            return Err("operator authorization required".into());
        }
        return mine(shared, None);
    }
    let mut node = lock(shared);
    if method == "POST" && (path == "/" || path == "/rpc") {
        let Ok(request) = serde_json::from_slice(body) else {
            return Ok(rpc::parse_error());
        };
        return Ok(rpc::reply(
            request,
            |h| node.chain.header(h),
            |hash| node.chain.header_by_hash(hash),
            node.chain.height(),
            node.chain.finalized(),
            Some(&node.chain.config),
        ));
    }
    if method == "POST" && path == "/transaction" {
        let tx = silt_runtime::SignedTx::decode_all(&mut &body[..]).map_err(|e| e.to_string())?;
        node.chain.submit(tx)?;
        return Ok(node.chain.pool_summary());
    }
    if let ("POST", ["preflight", height, actor]) = (method, parts.as_slice()) {
        let action = silt_runtime::Action::decode_all(&mut &body[..]).map_err(|e| e.to_string())?;
        return node.chain.preflight(
            height.parse().map_err(|_| "invalid finalized height")?,
            account(actor)?,
            action,
        );
    }
    if method == "POST" && path == "/checkpoint/ballot" {
        let request = agreement::Request::decode_all(&mut &body[..]).map_err(|e| e.to_string())?;
        return agreement::respond(&mut node, &request);
    }
    if method == "POST" && path == "/bootstrap-ratification/vote" {
        if !node.chain.config.bootstrap_ratification {
            return Err("bootstrap ratification is disabled".into());
        }
        let request =
            chain::RatificationRequest::decode_all(&mut &body[..]).map_err(|e| e.to_string())?;
        return recovery::vote(&mut node, &request);
    }
    if method == "GET" {
        match parts.as_slice() {
            ["sync", cmd @ ..] => sync::respond(&node.chain, cmd),
            ["mining"] => Ok(
                json!({"enabled":node.mining, "searching":node.mining_in_progress, "paused":node.paused}),
            ),
            ["pool"] => Ok(node.chain.pool_summary()),
            ["history"] => Ok(node.chain.history_info()),
            ["subnets", height, limit, after] => node.chain.subnet_page(
                height.parse().map_err(|_| "invalid height")?,
                limit.parse().map_err(|_| "invalid page size")?,
                after,
            ),
            ["holding", height, ticker, actor] => node.chain.holding(
                height.parse().map_err(|_| "invalid height")?,
                ticker,
                account(actor)?,
            ),
            ["economy"] => node.chain.economy_snapshot(node.chain.height()),
            ["economy", height] => node
                .chain
                .economy_snapshot(height.parse().map_err(|_| "invalid height")?),
            ["fee-quote", asset, actor, minimum] => node.chain.fee_quote(
                asset,
                account(actor)?,
                minimum.parse().map_err(|_| "invalid minimum price")?,
            ),
            ["launch-anchor"] => Ok(node.chain.launch_anchor_status()),
            ["launch-manifest"] => Ok(json!(node.chain.launch_manifest()?)),
            ["pool", id] => Ok(json!(node.chain.pending_wire(account(id)?.into())?)),
            ["checkpoint"] => agreement::status(&node),
            ["checkpoint", "branch", hash] => Ok(json!(hex::encode(codec::Encode::encode(
                &node.chain.branch(&account(hash)?)?
            )))),
            ["status"] => node.chain.status_with_readiness(node.guard_elections),
            ["bootstrap-work"] => Ok(json!(node.chain.retained_work_wire()?)),
            ["bootstrap-ratification", source] => {
                recovery::archived(&node.chain, &account(source)?)
            }
            ["block", h] => node.chain.summary(h.parse().map_err(|_| "invalid height")?),
            ["wire", h] => Ok(json!(node
                .chain
                .wire(h.parse().map_err(|_| "invalid height")?)?)),
            ["chain"] => Ok(
                json!({"genesis":hex::encode(node.chain.genesis),"hashes":node.chain.hashes(),
                    "finalized":node.chain.finalized(), "retainedWork":node.chain.retained_work_hint()}),
            ),
            ["vote", genesis, parent, h, id] => {
                let proposal = Proposal {
                    genesis: account(genesis)?,
                    parent: account(parent)?,
                    height: h.parse().map_err(|_| "invalid proposal height")?,
                    hash: account(id)?,
                };
                let s = node.signer.as_ref().ok_or("observer has no voting key")?;
                let vote = node.chain.vote(s, &proposal)?;
                Ok(json!(hex::encode(codec::Encode::encode(&vote))))
            }
            _ => Err("unknown public route".into()),
        }
    } else if method == "POST" {
        if !secret.is_some_and(|token| bearer == Some(token)) {
            return Err("operator authorization required".into());
        }
        let node = &mut *node;
        match parts.as_slice() {
            ["launch-manifest"] => {
                let manifest = launch_manifest::LaunchManifest::parse(body)?;
                if manifest.genesis()? != node.chain.genesis {
                    return Err("launch manifest belongs to a different genesis".into());
                }
                let (height, hash) = manifest.pin()?;
                node.chain.install_launch_anchor(height, hash)?;
                return Ok(node.chain.launch_anchor_status());
            }
            ["launch-anchor", height, hash] => {
                node.chain.install_launch_anchor(
                    height.parse().map_err(|_| "invalid launch height")?,
                    account(hash.strip_prefix("0x").unwrap_or(hash))?.into(),
                )?;
                return Ok(node.chain.launch_anchor_status());
            }
            ["pause"] => node.paused = true,
            ["resume"] => {
                node.paused = false;
                node.last_block = Instant::now();
            }
            ["mining", "on"] => node.mining = true,
            ["mining", "off"] => node.mining = false,
            ["transfer", amount, recipient] => node.chain.queue(
                node.signer.as_ref().ok_or("local key required")?,
                Action::Transfer {
                    to: account(recipient)?,
                    amount: amount.parse().map_err(|_| "invalid amount")?,
                },
            )?,
            ["bond", amount] => node.chain.queue(
                node.signer.as_ref().ok_or("local key required")?,
                Action::Bond {
                    amount: amount.parse().map_err(|_| "invalid amount")?,
                },
            )?,
            ["nominate", amount, target] => node.chain.queue(
                node.signer.as_ref().ok_or("local key required")?,
                Action::Nominate {
                    amount: amount.parse().map_err(|_| "invalid amount")?,
                    targets: vec![account(target)?],
                },
            )?,
            _ => return Err("unknown operator route".into()),
        }
        node.chain.summary(node.chain.height())
    } else {
        Err("unsupported method".into())
    }
}

fn serve(shared: &Shared, mut stream: TcpStream, secret: Option<&str>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let res = http::request(&mut stream).and_then(|(method, path, token, body)| {
        if secret.is_none() && !peers::permitted(&method, &path) {
            return Err("route unavailable on peer listener".into());
        }
        let bearer = secret.and(token.as_deref());
        route(shared, &method, &path, bearer, secret, &body)
    });
    match res {
        Ok(Value::Null) => {
            let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
        }
        Ok(body) => {
            let _ = http::reply(&mut stream, 200, &body);
        }
        Err(e) => {
            let code = if e == "operator authorization required"
                || e == "route unavailable on peer listener"
            {
                403
            } else {
                400
            };
            let _ = http::reply(&mut stream, code, &json!({"error":e}));
        }
    }
}
fn decode<T: DecodeAll>(v: &Value) -> Result<T> {
    let bytes = hex::decode(v.as_str().ok_or("expected hex")?).map_err(|e| e.to_string())?;
    T::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())
}
fn attempt_pos(shared: &Shared, peers: &[http::Peer], interval: Duration) -> Result<()> {
    let (active, transaction_pos, elapsed) = {
        let node = lock(shared);
        (
            node.chain.pos_active(),
            node.chain.transaction_pos(),
            node.last_block.elapsed(),
        )
    };
    if transaction_pos && elapsed < interval {
        return Ok(());
    }
    if !active || transaction_pos {
        return agreement::drive(shared, peers);
    }
    let (p, members, own_reply) = {
        let node = lock(shared);
        if node.paused || node.last_block.elapsed() < interval {
            return Ok(());
        }
        let p = node.chain.next_proposal()?;
        let members = node.chain.electorate()?.members.to_vec();
        let own_reply = node
            .signer
            .as_ref()
            .ok_or("observer has no voting key".to_string())
            .and_then(|s| node.chain.vote(s, &p))
            .map(|vote| json!(hex::encode(codec::Encode::encode(&vote))));
        (p, members, own_reply)
    };
    let path = format!(
        "/vote/{}/{}/{}/{}",
        hex::encode(p.genesis),
        hex::encode(p.parent),
        p.height,
        hex::encode(p.hash)
    );
    // The fixed session uses the weighted two-thirds threshold for ordinary
    // blocks. More restrictive signer/stake minimums apply to the handoff.
    let committee = silt_consensus::checkpoint::Committee {
        equal_votes: false,
        members: &members,
        min_signers: 1,
        min_stake: 0,
    };
    let votes = agreement::collect_replies(
        shared,
        peers,
        &committee,
        own_reply,
        move |port| http::get(port, &path),
        |v| silt_consensus::verify_vote(&p, v),
    );
    let mut node = lock(shared);
    if node.paused {
        return Ok(());
    }
    node.chain.finish_pos(&p, votes)?;
    node.last_block = Instant::now();
    Ok(())
}
// Snapshot the parent and pending transactions under the lock. Voting, peer sync and
// new transactions continue while the mining worker searches for a seal.
fn mine(shared: &Shared, automatic: Option<Duration>) -> Result<Value> {
    let job = {
        let mut n = lock(shared);
        if automatic.is_some_and(|interval| {
            !n.mining
                || n.paused
                || n.chain.pos_active()
                || n.mining_in_progress
                || n.last_block.elapsed() < interval
        }) {
            return Ok(Value::Null);
        }
        if n.mining_in_progress {
            return Err("another mining attempt is active".into());
        }
        let who = n.signer.as_ref().ok_or("miner key required")?.account();
        let job = match n.chain.mining_job(who, n.guard_elections) {
            Ok(job) => job,
            Err(error) => {
                if automatic.is_some() && n.guard_elections {
                    // Retry at the normal mining interval while waiting for stake.
                    n.last_block = Instant::now();
                }
                return Err(error);
            }
        };
        n.mining_in_progress = true;
        job
    };
    let nonce = job.search(|| {
        let n = lock(shared);
        (automatic.is_none() || (n.mining && !n.paused)) && n.chain.mining_parent_current(&job)
    });
    let mut n = lock(shared);
    n.mining_in_progress = false;
    if automatic.is_some() && (!n.mining || n.paused) {
        return Ok(Value::Null);
    }
    n.chain.finish_mining(
        job,
        nonce.ok_or("mining attempt stopped or parent changed")?,
    )?;
    n.last_block = Instant::now();
    if automatic.is_some() {
        Ok(Value::Null)
    } else {
        n.chain.summary(n.chain.height())
    }
}

fn background(shared: Shared, peers: Vec<http::Peer>, interval: Duration) {
    transactions::follow(Arc::clone(&shared), peers.clone());
    let sync_node = Arc::clone(&shared);
    let sync_peers = peers.clone();
    // A peer serving a slow historical sync must not occupy the validator's
    // checkpoint timer. Keep one sync worker and recheck fork choice at import.
    thread::spawn(move || loop {
        for &peer in &sync_peers {
            let _ = sync::from_peer(&sync_node, &sync_peers, peer);
        }
        let idle = lock(&sync_node).paused;
        thread::sleep(Duration::from_millis(if idle { 250 } else { 70 }));
    });
    // Continue work on unfinalized mining blocks even if the active ballot
    // is waiting on peers. A certificate does not constitute a mining subsidy.
    let mining_node = Arc::clone(&shared);
    thread::spawn(move || loop {
        let _ = mine(&mining_node, Some(interval));
        thread::sleep(Duration::from_millis(70));
    });
    loop {
        let _ = attempt_pos(&shared, &peers, interval);
        let idle = lock(&shared).paused;
        thread::sleep(if idle {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(70)
        });
    }
}
fn keygen(path: &Path) -> Result<()> {
    let mut seed = [0u8; 32];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(&seed)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    println!("{}", hex::encode(Signer::from_seed(&seed).account()));
    Ok(())
}
fn run(args: Vec<String>) -> Result<()> {
    if args.first().is_some_and(|arg| arg == "checkpoint") {
        return snapshot_cli::run(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "wallet") {
        return wallet::run(&args[1..]);
    }
    if args.len() == 2 && args[0] == "keygen" {
        return keygen(Path::new(&args[1]));
    }
    if args.first().map(String::as_str) != Some("run") {
        return Err("use keygen FILE or run --spec FILE --base-path DIR --port N --peers PORT,HOST:PORT [--peer-listen HOST:PORT] [--key FILE] [--mine] [--guard-elections] [--interval-ms N] [--launch-manifest FILE | --launch-anchor HEIGHT:HASH] [--trusted-finalized HEIGHT:HASH]".into());
    }
    let mut params = std::collections::BTreeMap::new();
    let mut it = args[1..].iter();
    let mut mining = false;
    let mut guard_elections = false;
    while let Some(flag) = it.next() {
        if flag == "--guard-elections" {
            guard_elections = true;
            continue;
        }
        if flag == "--mine" {
            mining = true;
            continue;
        }
        if ![
            "--spec",
            "--base-path",
            "--port",
            "--peer-listen",
            "--retain-blocks",
            "--bootstrap-limit",
            "--peers",
            "--key",
            "--interval-ms",
            "--trusted-finalized",
            "--launch-anchor",
            "--launch-manifest",
        ]
        .contains(&flag.as_str())
        {
            return Err(format!("unknown flag {flag}"));
        }
        params.insert(
            flag.as_str(),
            it.next().ok_or("missing option value")?.as_str(),
        );
    }
    let read = |k: &str| params.get(k).copied().ok_or_else(|| format!("missing {k}"));
    let cfg: Genesis =
        serde_json::from_slice(&fs::read(read("--spec")?).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    if guard_elections && !cfg.bootstrap_ratification {
        return Err("--guard-elections requires a v5 bootstrap-ratification genesis".into());
    }
    let dir = PathBuf::from(read("--base-path")?);
    let signer = if let Some(p) = params.get("--key") {
        let seed: [u8; 32] = fs::read(p)
            .map_err(|e| e.to_string())?
            .try_into()
            .map_err(|_| "key must be a 32-byte seed")?;
        Some(Signer::from_seed(&seed))
    } else {
        None
    };
    let port: u16 = read("--port")?.parse().map_err(|_| "invalid port")?;
    let peer_listener = params
        .get("--peer-listen")
        .map(|address| {
            TcpListener::bind(*address).map_err(|e| format!("could not bind peer listener: {e}"))
        })
        .transpose()?;
    let mut peers: Vec<http::Peer> = params
        .get("--peers")
        .copied()
        .unwrap_or("")
        .split(',')
        .filter(|v| !v.is_empty())
        .map(http::Peer::resolve)
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    peers.sort_unstable();
    peers.dedup();
    let advertised = peer_listener
        .as_ref()
        .map(TcpListener::local_addr)
        .transpose()
        .map_err(|e| e.to_string())?;
    peers.retain(|p| *p != http::Peer::from(port) && Some(p.socket()) != advertised);
    if peers.len() > 64 {
        return Err("at most 64 direct peer endpoints may be configured".into());
    }
    let ms: u64 = params
        .get("--interval-ms")
        .copied()
        .unwrap_or("3000")
        .parse()
        .map_err(|_| "invalid interval")?;
    if ms == 0 {
        return Err("zero proposal interval".into());
    }
    let token = env::var("SILT_CONTROL_TOKEN")
        .map_err(|_| "set a private SILT_CONTROL_TOKEN for operator RPC")?;
    if token.len() < 16 {
        return Err("operator token must be at least 16 bytes".into());
    }
    let mut chain = if let Some(file) = params.get("--launch-manifest") {
        if params.contains_key("--launch-anchor") {
            return Err("provide one launch manifest or one launch anchor".into());
        }
        let manifest =
            launch_manifest::LaunchManifest::parse(&fs::read(file).map_err(|e| e.to_string())?)?;
        Chain::open_with_launch_anchor(cfg, &dir, Some(manifest.pin()?), Some(manifest.genesis()?))?
    } else if let Some(value) = params.get("--launch-anchor") {
        let (height, raw_hash) = value
            .split_once(':')
            .ok_or("expected --launch-anchor HEIGHT:HASH")?;
        let pin = (
            height.parse().map_err(|_| "invalid launch height")?,
            account(raw_hash.strip_prefix("0x").unwrap_or(raw_hash))?.into(),
        );
        Chain::open_with_launch_anchor(cfg, &dir, Some(pin), None)?
    } else {
        Chain::open(cfg, &dir)?
    };
    if let Some(value) = params.get("--trusted-finalized") {
        let (height, raw_hash) = value
            .split_once(':')
            .ok_or("expected --trusted-finalized HEIGHT:HASH")?;
        chain.trust_finalized(
            height.parse().map_err(|_| "invalid checkpoint height")?,
            account(raw_hash.strip_prefix("0x").unwrap_or(raw_hash))?.into(),
        )?;
    }
    let listener = TcpListener::bind(http::local(port)).map_err(|e| e.to_string())?;
    if let Some(depth) = params.get("--retain-blocks") {
        chain.set_retention(
            depth.parse().map_err(|_| "invalid recent history depth")?,
            params
                .get("--bootstrap-limit")
                .map(|n| n.parse().map_err(|_| "invalid bootstrap limit"))
                .transpose()?,
        )?;
    } else if params.contains_key("--bootstrap-limit") {
        return Err("--bootstrap-limit requires --retain-blocks".into());
    }
    if chain.observer_only() && signer.is_some() {
        return Err("assisted checkpoint home is observer-only; use a separately genesis-verified signer home".into());
    }
    eprintln!(
        "Silt SDK node listening on 127.0.0.1:{port} at height {} genesis {}",
        chain.height(),
        hex::encode(chain.genesis)
    );
    let node = Arc::new(Mutex::new(Node {
        chain,
        signer,
        mining,
        mining_in_progress: false,
        guard_elections,
        paused: false,
        last_block: Instant::now(),
        proposal_interval: Duration::from_millis(ms),
        checkpoint_started: None,
        pending_checkpoint_reads: BTreeSet::new(),
    }));
    let worker = Arc::clone(&node);
    thread::spawn(move || background(worker, peers, Duration::from_millis(ms)));
    if let Some(listener) = peer_listener {
        eprintln!(
            "Peer protocol listening on {}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        let public = Arc::clone(&node);
        thread::spawn(move || {
            if let Err(e) = peers::listen(listener, public, None) {
                eprintln!("peer listener stopped: {e}");
            }
        });
    }
    peers::listen(listener, node, Some(token))
}
fn main() {
    if let Err(e) = run(env::args().skip(1).collect()) {
        eprintln!("silt-node: {e}");
        std::process::exit(1)
    }
}
