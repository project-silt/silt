use crate::{
    chain_spec,
    cli::{Cli, Subcommand},
    service,
};

use clap::{ArgMatches, CommandFactory, FromArgMatches, parser::ValueSource};
use node_subtensor_runtime::Block;
use sc_cli::SubstrateCli;
use sc_service::{
    Configuration,
    config::{ExecutorConfiguration, RpcConfiguration},
};

impl SubstrateCli for Cli {
    fn impl_name() -> String {
        "Silt Node".into()
    }

    fn impl_version() -> String {
        env!("SUBSTRATE_CLI_IMPL_VERSION").into()
    }

    fn description() -> String {
        env!("CARGO_PKG_DESCRIPTION").into()
    }

    fn author() -> String {
        env!("CARGO_PKG_AUTHORS").into()
    }

    fn support_url() -> String {
        "support.anonymous.an".into()
    }

    fn copyright_start_year() -> i32 {
        2017
    }

    fn load_spec(&self, id: &str) -> Result<Box<dyn sc_service::ChainSpec>, String> {
        Ok(match id {
            "finney" | "test_finney" | "devnet" | "" => {
                return Err(format!(
                    "chain '{id}' was removed in Silt phase 3; use dev, local, silt-local-fast, silt-local-long, silt-npos-single, silt-a13 or a JSON spec"
                ));
            }
            id if chain_spec::localnet::SeatsSetup::by_id(id).is_some() => Box::new(
                chain_spec::localnet::silt_config(
                    chain_spec::localnet::SeatsSetup::by_id(id).expect("checked above; qed"),
                )?,
            ),
            path => {
                let spec = chain_spec::ChainSpec::from_json_file(std::path::PathBuf::from(path))?;
                // W7 I-10: a Bittensor spec file (finney, testfinney, devnet: id "bittensor")
                // is refused by its content, not only by the built-in names above.
                if sc_service::ChainSpec::id(&spec) == "bittensor"
                    || sc_service::ChainSpec::protocol_id(&spec).is_some_and(|p| p.starts_with("bittensor"))
                {
                    return Err(format!("{path} is a Bittensor chain spec; Silt nodes refuse it"));
                }
                Box::new(spec)
            }
        })
    }
}

// Parse and run command line arguments
pub fn run() -> sc_cli::Result<()> {
    let cmd = Cli::command();
    let arg_matches = cmd.get_matches();
    let cli = Cli::from_arg_matches(&arg_matches)?;

    match &cli.subcommand {
        Some(Subcommand::Key(cmd)) => cmd.run(&cli),
        Some(Subcommand::BuildSpec(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.sync_run(|config| cmd.run(config.chain_spec, config.network))
        }
        Some(Subcommand::CheckBlock(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.async_run(|mut config| {
                let (client, _, import_queue, task_manager) = service::new_chain_ops(&mut config)?;
                Ok((cmd.run(client, import_queue), task_manager))
            })
        }
        Some(Subcommand::ExportBlocks(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.async_run(|mut config| {
                let (client, _, _, task_manager) = service::new_chain_ops(&mut config)?;
                Ok((cmd.run(client, config.database), task_manager))
            })
        }
        Some(Subcommand::ExportState(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.async_run(|mut config| {
                let (client, _, _, task_manager) = service::new_chain_ops(&mut config)?;
                Ok((cmd.run(client, config.chain_spec), task_manager))
            })
        }
        Some(Subcommand::ImportBlocks(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.async_run(|mut config| {
                let (client, _, import_queue, task_manager) = service::new_chain_ops(&mut config)?;
                Ok((cmd.run(client, import_queue), task_manager))
            })
        }
        Some(Subcommand::PurgeChain(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.sync_run(|config| cmd.run(config.database))
        }
        Some(Subcommand::Revert(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.async_run(|mut config| {
                let (client, backend, _, task_manager) = service::new_chain_ops(&mut config)?;
                Ok((cmd.run(client, backend, None), task_manager))
            })
        }
        #[cfg(feature = "runtime-benchmarks")]
        Some(Subcommand::Benchmark(cmd)) => {
            use crate::benchmarking::{
                RemarkBuilder, TransferKeepAliveBuilder, inherent_benchmark_data,
            };
            use frame_benchmarking_cli::{
                BenchmarkCmd, ExtrinsicFactory, SUBSTRATE_REFERENCE_HARDWARE,
            };
            use node_subtensor_runtime::EXISTENTIAL_DEPOSIT;
            use sc_service::PartialComponents;
            use sp_keyring::Sr25519Keyring;
            use sp_runtime::traits::HashingFor;

            let runner = cli.create_runner(cmd)?;

            runner.sync_run(|config| {
                let PartialComponents {
                    client, backend, ..
                } = crate::service::new_partial(&config, None)?;

                // This switch needs to be in the client, since the client decides
                // which sub-commands it wants to support.
                match cmd {
                    BenchmarkCmd::Pallet(cmd) => cmd
                        .run_with_spec::<HashingFor<Block>, crate::client::HostFunctions>(Some(
                            config.chain_spec,
                        )),
                    BenchmarkCmd::Block(cmd) => cmd.run(client),
                    BenchmarkCmd::Storage(cmd) => {
                        let db = backend.expose_db();
                        let storage = backend.expose_storage();
                        let shared_cache = backend.expose_shared_trie_cache();

                        cmd.run(config, client, db, storage, shared_cache)
                    }
                    BenchmarkCmd::Overhead(cmd) => {
                        let ext_builder = RemarkBuilder::new(client.clone());

                        cmd.run(
                            config.chain_spec.name().into(),
                            client,
                            inherent_benchmark_data()?,
                            Vec::new(),
                            &ext_builder,
                            false,
                        )
                    }
                    BenchmarkCmd::Extrinsic(cmd) => {
                        // Register the *Remark* and *TKA* builders.
                        let ext_factory = ExtrinsicFactory(vec![
                            Box::new(RemarkBuilder::new(client.clone())),
                            Box::new(TransferKeepAliveBuilder::new(
                                client.clone(),
                                Sr25519Keyring::Alice.to_account_id(),
                                EXISTENTIAL_DEPOSIT.into(),
                            )),
                        ]);

                        cmd.run(client, inherent_benchmark_data()?, Vec::new(), &ext_factory)
                    }
                    BenchmarkCmd::Machine(cmd) => {
                        cmd.run(&config, SUBSTRATE_REFERENCE_HARDWARE.clone())
                    }
                }
            })
        }
        Some(Subcommand::ChainInfo(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.sync_run(|config| cmd.run::<Block>(&config))
        }
        Some(Subcommand::PqPin(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            let dir = cmd.network_dir.clone();
            runner.sync_run(|config| {
                let dir = dir
                    .or(config.network.net_config_path.clone())
                    .ok_or_else(|| sc_cli::Error::Input("no network directory; pass --network-dir".into()))?;
                let pin = litep2p::silt_pq::local_pin(&dir)
                    .map_err(|e| sc_cli::Error::Input(format!("{}: {e}", dir.display())))?;
                println!("{}", litep2p::silt_pq::hex(&pin));
                eprintln!(
                    "pin of {} (SHA-256 of the DER ML-DSA-65 SubjectPublicKeyInfo); peers pin this \
                     node with --pq-peer-pin <this node's peer id>={}",
                    dir.join(litep2p::silt_pq::SEED_FILE).display(),
                    litep2p::silt_pq::hex(&pin)
                );
                Ok(())
            })
        }
        Some(Subcommand::SeatKey(cmd)) => {
            // R-M3: dev keys are for dev chains only.
            if let crate::seat_cli::SeatKeyCmd::InsertDev { ks, .. } = cmd {
                let spec = cli.load_spec(&ks.chain).map_err(sc_cli::Error::Input)?;
                if crate::service::is_real_network(&*spec) {
                    return Err(sc_cli::Error::Input(format!(
                        "insert-dev is refused for chain {}: dev keys are public",
                        spec.id()
                    )));
                }
            }
            crate::seat_cli::run_seat_key(cmd, |chain| Ok(cli.load_spec(chain)?.id().to_string()))
                .map_err(sc_cli::Error::Input)
        }
        Some(Subcommand::Emergency(cmd)) => {
            crate::seat_cli::run_emergency(cmd).map_err(sc_cli::Error::Input)
        }
        Some(Subcommand::V2Migration(cmd)) => {
            crate::v2_migration_cli::run(cmd, |chain| Ok(cli.load_spec(chain)?.id().to_string()))
                .map_err(sc_cli::Error::Input)
        }
        Some(Subcommand::MeasureConsensusBytes(cmd)) => {
            let runner = cli.create_runner(cmd)?;
            runner.sync_run(|mut config| {
                let (client, _, _, _task_manager) = service::new_chain_ops(&mut config)?;
                cmd.run(client)
            })
        }
        None => start_service(&arg_matches),
    }
}

#[allow(clippy::expect_used)]
fn start_service(arg_matches: &ArgMatches) -> Result<(), sc_cli::Error> {
    let cli = Cli::from_arg_matches(arg_matches).expect("Bad arg_matches");
    let runner = cli.create_runner(&cli.run)?;
    if sc_silt_finality::watermark::DISABLED {
        // C-L4: refuse by more than the id string. Only local or development chains (a live
        // spec is ChainType::Live, whatever its id), and never an id that names mainnet,
        // testnet or the v1 chain.
        // W7 re-check: the chain type and id are not in the genesis hash, so the genesis
        // state is checked too (a v1-migrated chain holds the predecessor record).
        let spec = &runner.config().chain_spec;
        let id = spec.id().to_string();
        if crate::service::is_real_network(&**spec) {
            return Err(sc_cli::Error::Input(format!(
                "this is a test build without the signing watermark; it refuses chain {id} ({:?})",
                spec.chain_type()
            )));
        }
        let banner = "TEST BUILD: no signing watermark; this node can double-sign (A13 slash test only)";
        eprintln!("\n*** {banner} ***\n");
        log::warn!("{banner}");
    }
    let options = service::SiltOptions {
        seat_keystore_path: cli.seat_keystore_path.clone(),
        voter: cli.silt_voter,
        skip_doppelganger: cli.silt_unsafe_skip_doppelganger,
        first_use_of_key: match cli.first_use_of_key.as_deref() {
            None => false,
            Some(sc_silt_finality::watermark::FIRST_USE_ACK) => true,
            Some(_) => {
                return Err(sc_cli::Error::Input(format!(
                    "--first-use-of-key needs the value {}: fence (stop for good) the node that ran the key first",
                    sc_silt_finality::watermark::FIRST_USE_ACK
                )));
            }
        },
        pq: crate::pqnet::PqOptions::parse(
            &cli.pq_peer_pin,
            cli.pq_max_pending_handshakes_per_ip,
        )
        .map_err(sc_cli::Error::Input)?,
    };
    runner
        .run_node_until_exit(|config| async move {
            let config = customise_config(arg_matches, config);
            service::build_full(config, cli.sealing, options).await
        })
        .map_err(Into::into)
}

#[allow(clippy::expect_used)]
fn customise_config(arg_matches: &ArgMatches, config: Configuration) -> Configuration {
    let cli = Cli::from_arg_matches(arg_matches).expect("Bad arg_matches");

    let mut config = override_default_heap_pages(config, 60_000);

    // Silt N1 (W7 N1-3): without --listen-addr, sc-cli makes non-validators (RPC nodes,
    // observers) listen on /ws only, which PQ node links refuse. Listen on plain TCP instead,
    // same port. An explicit /ws --listen-addr is still refused at start.
    if cli.run.network_params.listen_addr.is_empty() {
        config.network.listen_addresses =
            crate::pqnet::tcp_listen_defaults(&config.network.listen_addresses);
    }

    // If the operator did **not** supply `--rpc-rate-limit`, disable the limiter.
    if cli.run.rpc_params.rpc_rate_limit.is_none() {
        config.rpc.rate_limit = None;
    }

    // If the operator did **not** supply `--rpc-max-subscriptions-per-connection` set to high value.
    config.rpc.max_subs_per_conn = match arg_matches
        .value_source("rpc_max_subscriptions_per_connection")
    {
        Some(ValueSource::CommandLine) => cli.run.rpc_params.rpc_max_subscriptions_per_connection,
        _ => 10000,
    };

    // If the operator did **not** supply `--rpc-max-connections` set to high value.
    config.rpc.max_connections = match arg_matches.value_source("rpc_max_connections") {
        Some(ValueSource::CommandLine) => cli.run.rpc_params.rpc_max_connections,
        _ => 10000,
    };

    config
}

/// Override default heap pages
fn override_default_heap_pages(config: Configuration, pages: u64) -> Configuration {
    Configuration {
        impl_name: config.impl_name,
        impl_version: config.impl_version,
        role: config.role,
        tokio_handle: config.tokio_handle,
        transaction_pool: config.transaction_pool,
        network: config.network,
        keystore: config.keystore,
        database: config.database,
        trie_cache_maximum_size: config.trie_cache_maximum_size,
        warm_up_trie_cache: config.warm_up_trie_cache,
        state_pruning: config.state_pruning,
        blocks_pruning: config.blocks_pruning,
        chain_spec: config.chain_spec,
        wasm_runtime_overrides: config.wasm_runtime_overrides,
        prometheus_config: config.prometheus_config,
        telemetry_endpoints: config.telemetry_endpoints,
        offchain_worker: config.offchain_worker,
        force_authoring: config.force_authoring,
        disable_grandpa: config.disable_grandpa,
        dev_key_seed: config.dev_key_seed,
        tracing_targets: config.tracing_targets,
        tracing_receiver: config.tracing_receiver,
        announce_block: config.announce_block,
        data_path: config.data_path,
        base_path: config.base_path,
        executor: ExecutorConfiguration {
            default_heap_pages: Some(pages),
            wasm_method: config.executor.wasm_method,
            max_runtime_instances: config.executor.max_runtime_instances,
            runtime_cache_size: config.executor.runtime_cache_size,
        },
        rpc: RpcConfiguration {
            addr: config.rpc.addr,
            max_connections: config.rpc.max_connections,
            cors: config.rpc.cors,
            methods: config.rpc.methods,
            max_request_size: config.rpc.max_request_size,
            max_response_size: config.rpc.max_response_size,
            id_provider: config.rpc.id_provider,
            max_subs_per_conn: config.rpc.max_subs_per_conn,
            port: config.rpc.port,
            message_buffer_capacity: config.rpc.message_buffer_capacity,
            batch_config: config.rpc.batch_config,
            rate_limit: config.rpc.rate_limit,
            rate_limit_whitelisted_ips: config.rpc.rate_limit_whitelisted_ips,
            rate_limit_trust_proxy_headers: config.rpc.rate_limit_trust_proxy_headers,
        },
    }
}
