use crate::Block;
use crate::{
    consensus::{ImportVerifier, LaunchAnchor},
    finality, mining,
};
use sc_consensus::import_queue::{BasicQueue, ImportQueue};
use sc_network::{Litep2pNetworkBackend, NetworkBackend};
use sc_service::{Configuration, Error, TaskManager};
use silt_runtime::sdk::RuntimeApi;
use sp_blockchain::HeaderBackend;
use sp_core::H256;
use std::{path::Path, sync::Arc};

pub type Client = sc_service::TFullClient<
    Block,
    RuntimeApi,
    sc_executor::WasmExecutor<sp_io::SubstrateHostFunctions>,
>;
pub type Pool = sc_transaction_pool::TransactionPoolHandle<Block>;

fn isolated_namespace() -> Result<(), Error> {
    const IFF_UP: u32 = 0x1;
    const IFF_LOOPBACK: u32 = 0x8;
    let failure = |message: &str| Error::Other(format!("Silt network isolation: {message}"));
    let devices = std::fs::read_to_string("/proc/self/net/dev")
        .map_err(|_| failure("cannot inspect the Linux network namespace"))?;
    let mut loopback_up = false;
    for device in devices.lines().skip(2) {
        let (name, _) = device.split_once(':').ok_or_else(|| failure("invalid interface record"))?;
        let name = name.trim();
        let sys = Path::new("/sys/class/net").join(name);
        let flags = std::fs::read_to_string(sys.join("flags"))
            .ok().and_then(|s| u32::from_str_radix(s.trim().strip_prefix("0x")?, 16).ok())
            .ok_or_else(|| failure(&format!("cannot read flags for {name}")))?;
        if name == "lo" {
            loopback_up = flags & (IFF_UP | IFF_LOOPBACK) == (IFF_UP | IFF_LOOPBACK);
            continue;
        }
        // Docker's isolated Linux namespace may contain inactive, linkless
        // kernel fallback tunnels. A veth or physical NIC has a backing link
        // even when down. Neither a linked NIC nor an active tunnel is allowed.
        let iflink = std::fs::read_to_string(sys.join("iflink"))
            .ok().and_then(|s| s.trim().parse::<u32>().ok())
            .ok_or_else(|| failure(&format!("cannot read backing link for {name}")))?;
        if flags & IFF_UP != 0 || iflink != 0 {
            return Err(failure(&format!("non-loopback interface {name} is active or linked; use an isolated namespace and authenticated gateways")));
        }
    }
    if !loopback_up {
        return Err(failure("a working loopback interface is required"));
    }
    Ok(())
}

pub fn run(
    mut config: Configuration,
    mine_to: Option<[u8; 32]>,
    mine_until: Option<u32>,
    anchor: Option<LaunchAnchor>,
    validator_key: Option<&Path>,
    #[cfg(feature = "private-scp")] private_scp_anchor: Option<&Path>,
) -> Result<TaskManager, Error> {
    // Peers can advertise additional addresses during an established session. An
    // isolated network namespace also constrains these later SDK-initiated dials.
    isolated_namespace()?;
    if config.rpc.addr.iter().flatten().any(|endpoint| !endpoint.listen_addr.ip().is_loopback()) {
        return Err(Error::Other("Silt RPC listeners must use loopback. Expose the authenticated RPC gateway.".into()));
    }
    if config.prometheus_config.as_ref().is_some_and(|metrics| !metrics.port.ip().is_loopback()) {
        return Err(Error::Other("Silt metrics listeners must use loopback.".into()));
    }
    config.network.enable_dht_random_walk = false;
    let network = &config.network;
    let peers = network.boot_nodes.iter().chain(&network.default_peers_set.reserved_nodes);
    for address in network.listen_addresses.iter().chain(&network.public_addresses)
        .chain(peers.map(|peer| &peer.multiaddr))
    {
        use sc_network::multiaddr::Protocol;
        let mut parts = address.iter();
        let local = match parts.next() {
            Some(Protocol::Ip4(ip)) => ip.is_loopback(),
            Some(Protocol::Ip6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if !local || !matches!(parts.next(), Some(Protocol::Tcp(_))) || parts.next().is_some() {
            return Err(Error::Other(format!("Native peer address {address} must use a loopback TCP gateway.")));
        }
    }
    if !matches!(config.network.sync_mode, sc_network::config::SyncMode::Full) {
        return Err(Error::Other(
            "Silt requires full block-by-block synchronization".into(),
        ));
    }
    let executor = sc_service::new_wasm_executor::<sp_io::SubstrateHostFunctions>(&config.executor);
    let (client, backend, keystore, mut tasks) =
        sc_service::new_full_parts::<Block, RuntimeApi, _>(&config, None, executor, vec![])?;
    let client = Arc::new(client);
    #[cfg(feature = "private-scp")]
    let private_bytes = private_scp_anchor
        .map(|p| {
            if config.chain_spec.id() != "silt-sdk-testnet"
                || config.chain_spec.chain_type() != sc_service::ChainType::Local
            {
                return Err(Error::Other(
                    "SCP is restricted to the private local chain".into(),
                ));
            }
            if std::fs::metadata(p)?.len() > 1_048_576 {
                return Err(Error::Other("oversized private SCP anchor".into()));
            }
            std::fs::read(p).map_err(Error::from)
        })
        .transpose()?;
    #[cfg(not(feature = "private-scp"))]
    let private_bytes: Option<Vec<u8>> = None;
    let verifier = ImportVerifier::open(
        client.clone(),
        backend.clone(),
        anchor,
        private_bytes.as_deref(),
    )
    .map_err(Error::Other)?;
    #[cfg(feature = "private-scp")]
    if verifier.scp.is_some()
        && (anchor.is_some()
            || validator_key.is_some()
            || config.chain_spec.id() != "silt-sdk-testnet"
            || config.chain_spec.chain_type() != sc_service::ChainType::Local)
    {
        return Err(Error::Other(
            "the saved private SCP profile requires the local chain and forbids NPoS signing"
                .into(),
        ));
    }
    let pool = sc_transaction_pool::Builder::new(
        tasks.spawn_essential_handle(),
        client.clone(),
        config.role.is_authority().into(),
    )
    .with_options(config.transaction_pool.clone())
    .with_prometheus(config.prometheus_registry())
    .build();
    #[cfg(feature = "steward-wire")]
    let pool: Arc<Pool> = Arc::new(crate::release_pool::ReleasePool {
        inner: pool,
        api: sc_transaction_pool::FullChainApi::new(
            client.clone(), None, &tasks.spawn_essential_handle(),
        ),
    });
    let queue = BasicQueue::new(
        verifier.clone(),
        Box::new(verifier.clone()),
        Some(Box::new(verifier.clone())),
        &tasks.spawn_essential_handle(),
        config.prometheus_registry(),
    );
    let miner_queue = queue.service();
    let voter_queue = queue.service();
    let mut net_config = sc_network::config::FullNetworkConfiguration::<
        Block,
        H256,
        Litep2pNetworkBackend,
    >::new(&config.network, config.prometheus_registry().cloned());
    let (protocol, compact_protocol, receiver) = finality::protocol(&mut net_config, client.info().genesis_hash);
    let metrics =
        <Litep2pNetworkBackend as NetworkBackend<Block, H256>>::register_notification_metrics(
            config.prometheus_registry(),
        );
    let (network, system_rpc_tx, tx_handler_controller, sync_service, _) =
        sc_service::build_network(sc_service::BuildNetworkParams {
            config: &config,
            net_config,
            client: client.clone(),
            transaction_pool: pool.clone(),
            spawn_handle: tasks.spawn_handle(),
            spawn_essential_handle: tasks.spawn_essential_handle(),
            import_queue: queue,
            block_announce_validator_builder: None,
            warp_sync_config: None,
            block_relay: None,
            metrics,
            gap_sync_body_policy: None,
        })?;
    let journal = config
        .base_path
        .config_dir(config.chain_spec.id())
        .join("silt-votes");
    finality::start(
        &tasks,
        finality::Tasks {
            verifier: verifier.clone(),
            pool: pool.clone(),
            network: network.clone(),
            sync: sync_service.clone(),
            max_blocks_per_request: config.network.max_blocks_per_request,
            protocol,
            compact_protocol,
            receiver,
            imports: voter_queue,
        },
        validator_key,
        &journal,
    )
    .map_err(Error::Other)?;
    #[cfg(feature = "private-scp")]
    let scp_pool = pool.clone();
    sc_service::spawn_tasks(sc_service::SpawnTasksParams {
        network: Arc::new(network),
        client: client.clone(),
        keystore: keystore.keystore(),
        task_manager: &mut tasks,
        transaction_pool: pool.clone(),
        backend,
        rpc_builder: Box::new(move |_| {
            let mut rpc = jsonrpsee::RpcModule::new(());
            #[cfg(feature = "private-scp")]
            if verifier.scp.is_some() {
                crate::private_scp::register_rpc(&mut rpc, verifier.clone(), scp_pool.clone())?;
            }
            let v = verifier.clone();
            rpc.register_method("silt_electionManifest", move |_, _, _| -> Result<_, jsonrpsee::types::ErrorObjectOwned> {
                let info = v.client.info();
                let manifest = || -> Result<serde_json::Value, String> {
                    let state = v.state(info.best_hash)?;
                    let Some(height) = state.first_election else { return Ok(serde_json::Value::Null); };
                    let hash = v.ancestor(info.best_hash, height)?;
                    Ok(serde_json::json!({"genesis":info.genesis_hash, "height":height, "hash":hash, "committee":v.state(hash)?.committee}))
                };
                manifest().map_err(|e| jsonrpsee::types::ErrorObjectOwned::owned(-32000, e, None::<bool>))
            }).map_err(|e| Error::Other(e.to_string()))?;
            Ok(rpc)
        }),
        system_rpc_tx,
        tx_handler_controller,
        sync_service,
        config,
        telemetry: None,
        tracing_execute_block: None,
    })?;
    if let Some(account) = mine_to {
        tasks.spawn_essential_handle().spawn_blocking(
            "silt-mining",
            Some("block-authoring"),
            mining::run(client, pool, miner_queue, account, mine_until),
        );
    }
    Ok(tasks)
}
