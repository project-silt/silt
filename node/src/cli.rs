use sc_cli::RunCmd;
use std::path::PathBuf;

#[derive(Debug, clap::Parser)]
pub struct Cli {
    #[command(subcommand)]
    pub subcommand: Option<Subcommand>,

    #[clap(flatten)]
    pub run: RunCmd,

    /// Choose sealing method: manual, instant, or interval=<ms>.
    #[arg(long)]
    pub sealing: Option<Sealing>,

    /// Seat keystore directory (default `<base>/chains/<chain id>/seat-keys`).
    #[arg(long, value_name = "DIR")]
    pub seat_keystore_path: Option<PathBuf>,

    /// Take part in Silt finality votes with this node's committee seats (`false` makes the
    /// node a finality observer; it still finalizes from commits).
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    pub silt_voter: bool,

    /// Skip the doppelganger check on start (tests only: a second node running the same
    /// seat key would then be slashed).
    #[arg(long, default_value_t = false)]
    pub silt_unsafe_skip_doppelganger: bool,

    /// Let seat keys that have no signing watermark sign, after a 65 s listen and only above
    /// the highest slot and round this node sees (the dead-disk standby handover,
    /// silt/NPOS.md 6.3). The value must be `i-have-fenced-the-primary`: the old node must be
    /// stopped for good first, or its key gets slashed.
    #[arg(long, value_name = "ACK")]
    pub first_use_of_key: Option<String>,

    /// Node-to-node encryption (silt/PQNET-N1.md). `hybrid` (default): post-quantum TLS
    /// (X25519MLKEM768, ML-DSA-65) with every upgraded node, classic Noise with older nodes.
    /// `pq-only`: refuse Noise in both directions; every reserved, sentry and boot node must
    /// then have a `--pq-peer-pin`.
    #[arg(long, value_name = "MODE", default_value = "hybrid", value_parser = ["hybrid", "pq-only"])]
    pub pq_network: String,

    /// Pin a peer's post-quantum key: `<PEER_ID>=<PIN>`, where PIN is the 64-hex SHA-256 of
    /// the peer's DER ML-DSA-65 SubjectPublicKeyInfo (the peer prints it with `silt-node
    /// pq-pin`). A pinned peer must use post-quantum TLS with that key, in both directions,
    /// and never falls back to Noise. Repeat the flag; at most two pins per peer (rotation).
    #[arg(long, value_name = "PEER_ID=PIN")]
    pub pq_peer_pin: Vec<String>,

    /// Most unfinished inbound handshakes accepted from one IP address.
    #[arg(long, value_name = "COUNT", default_value_t = 8)]
    pub pq_max_pending_handshakes_per_ip: usize,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, clap::Subcommand)]
pub enum Subcommand {
    // Key management cli utilities
    #[command(subcommand)]
    Key(sc_cli::KeySubcommand),

    // Build a chain specification.
    BuildSpec(sc_cli::BuildSpecCmd),

    // Validate blocks.
    CheckBlock(sc_cli::CheckBlockCmd),

    // Export blocks.
    ExportBlocks(sc_cli::ExportBlocksCmd),

    // Export the state of a given block into a chain spec.
    ExportState(sc_cli::ExportStateCmd),

    // Import blocks.
    ImportBlocks(sc_cli::ImportBlocksCmd),

    // Remove the whole chain.
    PurgeChain(sc_cli::PurgeChainCmd),

    // Revert the chain to a previous state.
    Revert(sc_cli::RevertCmd),

    // Sub-commands concerned with benchmarking.
    #[cfg(feature = "runtime-benchmarks")]
    #[command(subcommand)]
    Benchmark(frame_benchmarking_cli::BenchmarkCmd),

    // Db meta columns information.
    ChainInfo(sc_cli::ChainInfoCmd),

    /// Print this node's post-quantum network pin (SHA-256 of the DER ML-DSA-65 SPKI of
    /// `<network dir>/peer-ml-dsa-65.seed`), creating the seed file (mode 0600) if missing.
    #[command(name = "pq-pin")]
    PqPin(PqPinCmd),

    /// Seat keys (ML-DSA-65) for Silt slots and Silt finality.
    #[command(subcommand, name = "seat-key")]
    SeatKey(crate::seat_cli::SeatKeyCmd),

    /// The emergency committee re-draw key (offline).
    #[command(subcommand)]
    Emergency(crate::seat_cli::EmergencyCmd),

    /// Silt v2 migration: seat-key declarations (silt/V2-MIGRATION.md section 8).
    #[command(subcommand, name = "v2-migration")]
    V2Migration(crate::v2_migration_cli::V2MigrationCmd),

    /// Measure the bytes consensus adds to blocks between two heights.
    #[command(name = "measure-consensus-bytes")]
    MeasureConsensusBytes(crate::measure::MeasureCmd),
}


/// Available Sealing methods.
#[derive(Copy, Clone, Debug, Default)]
pub enum Sealing {
    /// Seal using rpc method.
    #[default]
    Manual,
    /// Seal when transaction is executed.
    Instant,
    /// Seal on a fixed timer interval.  Value is the period in milliseconds.
    Interval(u64),
}

impl std::str::FromStr for Sealing {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "manual" => Ok(Sealing::Manual),
            "instant" => Ok(Sealing::Instant),
            s => s
                .parse::<u64>()
                .map(Sealing::Interval)
                .map_err(|_| format!(
                    "unknown sealing mode '{s}': expected 'manual', 'instant', or a number of milliseconds"
                )),
        }
    }
}

/// `silt-node pq-pin`.
#[derive(Debug, Clone, clap::Parser)]
pub struct PqPinCmd {
    /// Network directory holding `peer-ml-dsa-65.seed` (default: the chain's network
    /// directory under the base path, the same place as the node key).
    #[arg(long, value_name = "DIR")]
    pub network_dir: Option<PathBuf>,

    #[allow(missing_docs)]
    #[clap(flatten)]
    pub shared_params: sc_cli::SharedParams,
}

impl sc_cli::CliConfiguration for PqPinCmd {
    fn shared_params(&self) -> &sc_cli::SharedParams {
        &self.shared_params
    }
}
