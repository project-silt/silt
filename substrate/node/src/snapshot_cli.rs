//! Offline, explicitly trusted state transfer for a fresh read-only observer.
use crate::{
    account,
    chain::{Chain, Result},
    launch_manifest::LaunchManifest,
};
use silt_runtime::Genesis;
use std::{collections::BTreeMap, fs, path::Path};

pub fn run(args: &[String]) -> Result<()> {
    let (mode, options) = args
        .split_first()
        .ok_or("use checkpoint export or checkpoint import")?;
    let allowed = match mode.as_str() {
        "export" => &[
            "--base-path",
            "--spec",
            "--height",
            "--out",
            "--retain-blocks",
        ][..],
        "import" => &[
            "--base-path",
            "--spec",
            "--file",
            "--trusted-finalized",
            "--snapshot-digest",
            "--launch-manifest",
        ][..],
        _ => return Err("use checkpoint export or checkpoint import".into()),
    };
    if options.len() % 2 != 0 {
        return Err("checkpoint option needs a value".into());
    }
    let mut params = BTreeMap::new();
    for pair in options.chunks_exact(2) {
        if !allowed.contains(&pair[0].as_str())
            || params.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err("unknown or repeated checkpoint option".into());
        }
    }
    let read = |key: &str| {
        params
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing {key}"))
    };
    let config: Genesis =
        serde_json::from_slice(&fs::read(read("--spec")?).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let dir = Path::new(read("--base-path")?);
    if mode == "export" {
        if !dir.join("chain.scale").is_file() {
            return Err("export needs an existing stopped archive or verified local node".into());
        }
        let chain = Chain::open(config, dir)?;
        let info = chain.export_observer_checkpoint(
            read("--height")?
                .parse()
                .map_err(|_| "invalid export height")?,
            read("--retain-blocks")?
                .parse()
                .map_err(|_| "invalid retention depth")?,
            Path::new(read("--out")?),
        )?;
        println!("{}", info);
    } else {
        let data = fs::read(read("--file")?).map_err(|e| e.to_string())?;
        let (h, hash) = read("--trusted-finalized")?
            .split_once(':')
            .ok_or("expected HEIGHT:HASH")?;
        let height = h
            .parse::<u32>()
            .map_err(|_| "invalid trusted finalized height")?;
        let hash = account(hash.trim_start_matches("0x"))?.into();
        let digest = account(read("--snapshot-digest")?.trim_start_matches("0x"))?.into();
        let manifest = LaunchManifest::parse(
            &fs::read(read("--launch-manifest")?).map_err(|e| e.to_string())?,
        )?;
        // Never open or modify a validator's existing journals during assisted import.
        fs::create_dir(dir)
            .map_err(|e| format!("assisted import requires a new observer directory: {e}"))?;
        let mut chain = Chain::open_with_launch_anchor(
            config,
            dir,
            Some(manifest.pin()?),
            Some(manifest.genesis()?),
        )?;
        chain.import_observer_checkpoint(&data, height, hash, digest)?;
        println!("{}", chain.history_info());
    }
    Ok(())
}
