use clap::{Parser, Subcommand};
use sc_cli::{RunCmd, SubstrateCli};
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
}

#[derive(Subcommand)]
enum Command {
    /// Print the full SDK raw chain spec for these Silt parameters and runtime Wasm.
    BuildSpec {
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

fn main() -> sc_cli::Result<()> {
    let cli = <Cli as SubstrateCli>::from_args();
    if let Some(Command::BuildSpec {
        parameters,
        runtime_wasm,
    }) = &cli.command
    {
        let spec = serde_json::from_slice(&std::fs::read(parameters)?)
            .map_err(|e| sc_cli::Error::Input(e.to_string()))?;
        let chain = chain_spec::build(&spec, std::fs::read(runtime_wasm)?)?;
        println!("{}", chain.as_json(true)?);
        return Ok(());
    }
    let runner = cli.create_runner(&cli.run)?;
    Ok(runner.run_node_until_exit(move |config| async move {
        service::run(
            config,
            cli.mine_to,
            cli.mine_until,
            cli.election_anchor,
            cli.validator_key.as_deref(),
        )
    })?)
}
