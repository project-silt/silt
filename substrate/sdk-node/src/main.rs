use clap::{Parser, Subcommand};
use sc_cli::{DefaultConfigurationValues, NetworkParams, RunCmd, SubstrateCli};
use sc_network::{multiaddr::Protocol, Multiaddr};
use sc_service::{ChainSpec, GenericChainSpec};
use silt_sdk_node::{chain_spec, consensus::LaunchAnchor, service};
use sp_core::crypto::{AccountId32, Ss58AddressFormat, Ss58Codec};
use std::path::PathBuf;

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    run: RunCmd,
    /// Mine to this public Silt receiving address. Start without this flag to observe.
    #[arg(long, value_parser = reward_account)]
    mine_to: Option<[u8; 32]>,
    /// Stop local nonce searches after this height. Peer block import continues normally.
    #[arg(long, requires = "mine_to")]
    mine_until: Option<u32>,
    /// The independently compared first funded election HEIGHT:0xHASH on this genesis.
    #[arg(long)]
    election_anchor: Option<LaunchAnchor>,
    /// Sign only when this private ML-DSA seed is elected by the funded Silt state.
    #[arg(long)]
    validator_key: Option<PathBuf>,
    /// Pin a private experimental SCP trust file on the local test chain.
    #[cfg(feature = "private-scp")]
    #[arg(long, conflicts_with_all = ["election_anchor","validator_key"])]
    private_scp_anchor: Option<PathBuf>,
    /// Resume the production handoff on the node's canonical terminal PoW block.
    #[cfg(feature = "mainnet-scp-v45")]
    #[arg(long, conflicts_with_all = ["private_scp_anchor", "election_anchor", "validator_key"])]
    mainnet_scp_roster: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Remove unfinalized blocks from the tip. A stopped node left on a minority
    /// branch by a long partition reverts past the fork point, then resyncs.
    Revert(sc_cli::RevertCmd),
    /// Print one unsigned SCALE extrinsic carrying a genesis-authorized runtime.
    EncodeUpgrade {
        #[arg(long)]
        runtime_wasm: PathBuf,
    },
    /// Print the full SDK raw chain spec for these Silt parameters and runtime Wasm.
    BuildSpec {
        /// Apply the reviewed mainnet candidate handoff heights and quorums.
        /// Supply the remaining genesis parameters for an offline candidate.
        #[arg(long)]
        mainnet_candidate: bool,
        /// Build the public Silt chain using the reviewed runtime and launch policy.
        #[arg(long, conflicts_with = "mainnet_candidate")]
        mainnet: bool,
        #[arg(long)]
        parameters: PathBuf,
        #[arg(long)]
        runtime_wasm: PathBuf,
    },
}

fn reward_account(value: &str) -> Result<[u8; 32], String> {
    let (account, format) =
        AccountId32::from_ss58check_with_version(value).map_err(|e| e.to_string())?;
    if format != Ss58AddressFormat::custom(42) {
        return Err("expected a prefix-42 Silt address".into());
    }
    Ok(account.into())
}

impl SubstrateCli for Cli {
    fn impl_name() -> String {
        "Silt".into()
    }
    fn impl_version() -> String {
        env!("CARGO_PKG_VERSION").into()
    }
    fn description() -> String {
        "Silt standalone Substrate node".into()
    }
    fn author() -> String {
        "Silt contributors".into()
    }
    fn support_url() -> String {
        String::new()
    }
    fn copyright_start_year() -> i32 {
        2026
    }
    fn load_spec(&self, id: &str) -> Result<Box<dyn ChainSpec>, String> {
        if id.is_empty() {
            return Err("provide --chain with the shared raw Silt chain specification".into());
        }
        let spec: GenericChainSpec = GenericChainSpec::from_json_file(id.into())?;
        Ok(Box::new(spec))
    }
}

fn configure_listeners(network: &mut NetworkParams) -> sc_cli::Result<()> {
    if network.force_enable_webrtc {
        return Err(sc_cli::Error::Input(
            "WebRTC/DTLS is disabled in this Silt release. Use a TCP listen address.".into(),
        ));
    }
    network.no_mdns = true;
    if network.listen_addr.is_empty() {
        // Upstream can implicitly open UDP/WebRTC listeners on observer nodes.
        let port = network.port.unwrap_or_else(<()>::p2p_listen_port);
        network.listen_addr = [
            Protocol::Ip4(std::net::Ipv4Addr::UNSPECIFIED),
            Protocol::Ip6(std::net::Ipv6Addr::UNSPECIFIED),
        ]
        .into_iter()
        .map(|ip| Multiaddr::empty().with(ip).with(Protocol::Tcp(port)))
        .collect();
    }
    Ok(())
}

fn main() -> sc_cli::Result<()> {
    let mut cli = <Cli as SubstrateCli>::from_args();
    if let Some(Command::EncodeUpgrade { runtime_wasm }) = &cli.command {
        use codec::Encode;
        let call = silt_runtime::sdk::upgrade::extrinsic(std::fs::read(runtime_wasm)?)
            .map_err(|e| sc_cli::Error::Input(e.into()))?;
        println!("{}", sp_core::bytes::to_hex(&call.encode(), false));
        return Ok(());
    }
    if let Some(Command::BuildSpec {
        mainnet_candidate,
        mainnet,
        parameters,
        runtime_wasm,
    }) = &cli.command
    {
        let spec = serde_json::from_slice(&std::fs::read(parameters)?)
            .map_err(|e| sc_cli::Error::Input(e.to_string()))?;
        let wasm = std::fs::read(runtime_wasm)?;
        let chain = if *mainnet {
            chain_spec::build_mainnet(spec, wasm)?
        } else if *mainnet_candidate {
            chain_spec::build_mainnet_candidate(spec, wasm)?
        } else {
            chain_spec::build_from_parameters(spec, wasm)?
        };
        println!("{}", chain.as_json(true)?);
        return Ok(());
    }
    if let Some(Command::Revert(cmd)) = &cli.command {
        let runner = cli.create_runner(cmd)?;
        return runner.async_run(|config| {
            let (client, backend, tasks) = service::open(&config)?;
            Ok::<_, sc_cli::Error>((cmd.run(client, backend, None), tasks))
        });
    }
    configure_listeners(&mut cli.run.network_params)?;
    let runner = cli.create_runner(&cli.run)?;
    Ok(runner.run_node_until_exit(move |config| async move {
        service::run(
            config,
            cli.mine_to,
            cli.mine_until,
            cli.election_anchor,
            cli.validator_key.as_deref(),
            #[cfg(feature = "private-scp")]
            cli.private_scp_anchor.as_deref(),
            #[cfg(feature = "mainnet-scp-v45")]
            cli.mainnet_scp_roster.as_deref(),
        )
    })?)
}
