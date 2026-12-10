//! `seat-key` and `emergency` subcommands.
//!
//! Seat keys are ML-DSA-65 seeds kept one file per key in the seat keystore
//! (`<base>/chains/<chain id>/seat-keys/`, or `--seat-keystore-path`). Only seeds are stored;
//! commands print key hashes and public keys, never seeds.

use codec::Encode;
use sc_silt_finality::SeatKeystore;
use sp_core::{H256, crypto::Ss58Codec};
use sp_runtime::AccountId32;
use sp_silt_consensus::{EmergencyRedraw, KeyHash, Signer, context, emergency_payload, pop_payload};
use std::path::PathBuf;

/// Where the seat keystore lives.
#[derive(Debug, Clone, clap::Args)]
pub struct KeystoreArgs {
    /// Seat keystore directory (overrides `--base-path`/`--chain`).
    #[arg(long, value_name = "DIR")]
    pub seat_keystore_path: Option<PathBuf>,
    /// Node base path.
    #[arg(long, short = 'd', value_name = "PATH")]
    pub base_path: Option<PathBuf>,
    /// Chain spec (`dev`, `local`, `silt-local-fast`, `silt-local-long` or a JSON file).
    #[arg(long, default_value = "dev")]
    pub chain: String,
}

#[derive(Debug, Clone, clap::Subcommand)]
pub enum SeatKeyCmd {
    /// Generate a new seat key from the OS random number generator.
    Generate(KeystoreArgs),
    /// Insert a seed (32 bytes hex, in a file) into the keystore.
    Insert {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long, value_name = "FILE")]
        seed_file: PathBuf,
    },
    /// Insert the public test key of a dev seat name (`One`, `Node1-Seat1`, …). Test chains only.
    InsertDev {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long)]
        name: String,
    },
    /// List key hashes in the keystore.
    List(KeystoreArgs),
    /// Print a key's public key (hex).
    Inspect {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long)]
        key_hash: String,
    },
    /// Print the proof of possession that `seats.bond_seat` needs.
    SignPop {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long)]
        key_hash: String,
        /// The bonding account (SS58).
        #[arg(long)]
        account: String,
        /// Genesis hash of the chain.
        #[arg(long)]
        genesis: String,
    },
}

#[derive(Debug, Clone, clap::Subcommand)]
pub enum EmergencyCmd {
    /// Generate an emergency key seed file (keep it offline) and print its public key.
    Keygen {
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
    },
    /// Sign an emergency committee re-draw.
    SignRedraw {
        #[arg(long, value_name = "FILE")]
        seed_file: PathBuf,
        #[arg(long)]
        genesis: String,
        #[arg(long)]
        nonce: u32,
        #[arg(long)]
        finalized_number: u32,
        #[arg(long)]
        finalized_hash: String,
    },
}

pub(crate) fn h256(s: &str) -> Result<H256, String> {
    let raw = hex::decode(s.trim().trim_start_matches("0x")).map_err(|e| e.to_string())?;
    if raw.len() != 32 {
        return Err("expected 32 bytes of hex".into());
    }
    Ok(H256::from_slice(&raw))
}

pub(crate) fn read_seed(path: &PathBuf) -> Result<[u8; 32], String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(h256(&text)?.0)
}

/// The seat keystore directory for a chain id.
pub fn keystore_dir(base: &std::path::Path, chain_id: &str) -> PathBuf {
    base.join("chains").join(chain_id).join("seat-keys")
}

pub(crate) fn open(ks: &KeystoreArgs, chain_id: impl FnOnce(&str) -> Result<String, String>) -> Result<SeatKeystore, String> {
    let dir = match (&ks.seat_keystore_path, &ks.base_path) {
        (Some(p), _) => p.clone(),
        (None, Some(base)) => keystore_dir(base, &chain_id(&ks.chain)?),
        (None, None) => return Err("give --seat-keystore-path or --base-path".into()),
    };
    SeatKeystore::open(&dir)
}

pub(crate) fn signer(ks: &SeatKeystore, key_hash: &str) -> Result<std::sync::Arc<Signer>, String> {
    let kh: KeyHash = h256(key_hash)?;
    ks.signer(&kh).ok_or_else(|| format!("no key {kh:?} in the seat keystore"))
}

pub fn run_seat_key(cmd: &SeatKeyCmd, chain_id: impl Fn(&str) -> Result<String, String>) -> Result<(), String> {
    match cmd {
        SeatKeyCmd::Generate(ks) => {
            let store = open(ks, &chain_id)?;
            let kh = store.generate()?;
            let s = signer(&store, &format!("{kh:?}"))?;
            println!("key_hash: {kh:?}");
            println!("public:   0x{}", hex::encode(s.public().public.as_slice()));
        }
        SeatKeyCmd::Insert { ks, seed_file } => {
            let store = open(ks, &chain_id)?;
            println!("key_hash: {:?}", store.insert_seed(read_seed(seed_file)?)?);
        }
        SeatKeyCmd::InsertDev { ks, name } => {
            let store = open(ks, &chain_id)?;
            // Public dev keys (tests only): their watermark starts at zero.
            let kh = store.insert_unused_seed(sp_silt_consensus::dev_seed(&format!("//{name}")))?;
            println!("key_hash: {kh:?}");
        }
        SeatKeyCmd::List(ks) => {
            for kh in open(ks, &chain_id)?.key_hashes() {
                println!("{kh:?}");
            }
        }
        SeatKeyCmd::Inspect { ks, key_hash } => {
            let s = signer(&open(ks, &chain_id)?, key_hash)?;
            println!("0x{}", hex::encode(s.public().public.as_slice()));
        }
        SeatKeyCmd::SignPop { ks, key_hash, account, genesis } => {
            let s = signer(&open(ks, &chain_id)?, key_hash)?;
            let who = AccountId32::from_ss58check(account).map_err(|e| format!("account: {e:?}"))?;
            let sig = s.sign(context::SEAT_POP, &pop_payload(&h256(genesis)?, &who, &s.key_hash()));
            println!("0x{}", hex::encode(sig.0));
        }
    }
    Ok(())
}

pub fn run_emergency(cmd: &EmergencyCmd) -> Result<(), String> {
    match cmd {
        EmergencyCmd::Keygen { out } => {
            use rand::RngCore;
            let mut seed = [0u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut seed);
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            use std::io::Write;
            opts.open(out)
                .and_then(|mut f| f.write_all(format!("0x{}\n", hex::encode(seed)).as_bytes()))
                .map_err(|e| format!("{}: {e}", out.display()))?;
            let s = Signer::from_seed(seed);
            println!("seed written to {}", out.display());
            println!("public: 0x{}", hex::encode(s.public().public.as_slice()));
        }
        EmergencyCmd::SignRedraw { seed_file, genesis, nonce, finalized_number, finalized_hash } => {
            let s = Signer::from_seed(read_seed(seed_file)?);
            let msg = EmergencyRedraw {
                nonce: *nonce,
                finalized_number: *finalized_number,
                finalized_hash: h256(finalized_hash)?,
            };
            let sig = s.sign(
                context::EMERGENCY_REDRAW,
                &emergency_payload(&h256(genesis)?, msg.nonce, msg.finalized_number, &msg.finalized_hash),
            );
            println!("message:   0x{}", hex::encode(msg.encode()));
            println!("signature: 0x{}", hex::encode(sig.0));
        }
    }
    Ok(())
}
