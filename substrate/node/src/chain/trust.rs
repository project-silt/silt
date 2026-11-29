//! Common first-election anchor and optional finalized checkpoint for returning operators.
use super::*;

impl Chain {
    // First-election finality uses one configured SILT block as its trust root.
    // The hash is learned after mining, so it cannot be encoded into the
    // genesis block whose hash is already part of that mining proof.
    pub(super) fn check_launch_parameters(&self, h: u32, hash: H256) -> Result<()> {
        if !self.config.anchored_launch {
            return Err("this genesis does not use a common launch anchor".into());
        }
        let remaining = self.config.pow_blocks - self.config.bootstrap_height;
        if h < self.config.bootstrap_height
            || h == 0
            || hash == H256::zero()
            || h.checked_add(remaining)
                .and_then(|n| n.checked_add(1))
                .is_none()
        {
            return Err("invalid launch anchor height or hash".into());
        }
        if self
            .trusted
            .is_some_and(|(at, expected)| at == h && expected != hash)
        {
            return Err(
                "launch anchor conflicts with the trusted finalized hash at this height".into(),
            );
        }
        Ok(())
    }

    pub(super) fn load_launch_anchor(&mut self) -> Result<()> {
        match fs::read(self.directory.join("launch-anchor.scale")) {
            Ok(bytes) => {
                let (genesis, h, hash) = <([u8; 32], u32, H256)>::decode_all(&mut &bytes[..])
                    .map_err(|e| e.to_string())?;
                if genesis != self.genesis {
                    return Err("stored launch anchor has another genesis".into());
                }
                self.check_launch_parameters(h, hash)?;
                self.launch_anchor = Some((h, hash));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }

    pub fn install_launch_anchor(&mut self, h: u32, hash: H256) -> Result<()> {
        self.check_launch_parameters(h, hash)?;
        if let Some(old) = self.launch_anchor {
            return if old == (h, hash) {
                Ok(())
            } else {
                Err("this data directory is committed to another launch anchor".into())
            };
        }
        if self.header(h).is_some_and(|header| header.hash() == hash)
            && self.first_election_height() != Some(h)
        {
            return Err("the supplied mining block did not elect the first validator set".into());
        }
        let tmp = self.directory.join("launch-anchor.new");
        let bytes = (self.genesis, h, hash).encode();
        fs::File::create(&tmp)
            .and_then(|mut f| {
                f.write_all(&bytes)?;
                f.sync_all()
            })
            .and_then(|()| fs::rename(tmp, self.directory.join("launch-anchor.scale")))
            .map_err(|e| e.to_string())?;
        // No signature may leave this process if publication durability is uncertain.
        storage::indeterminate(fs::File::open(&self.directory).and_then(|d| d.sync_all()));
        self.launch_anchor = Some((h, hash));
        Ok(())
    }

    fn launch_candidate(&self) -> Option<(u32, H256)> {
        if !self.config.anchored_launch {
            return None;
        }
        let h = self.first_election_height()?;
        Some((h, self.header(h)?.hash()))
    }

    pub fn launch_anchor_status(&self) -> Value {
        let describe = |(h, hash): (u32, H256)| json!({"height": h, "hash": hex::encode(hash)});
        json!({
            "required": self.config.anchored_launch, "genesis": hex::encode(self.genesis),
            "candidate": self.launch_candidate().map(describe),
            "configured": self.launch_anchor.map(describe), "matched": self.launch_anchor_matches(),
        })
    }

    pub fn launch_manifest(&self) -> Result<crate::launch_manifest::LaunchManifest> {
        let (height, hash) = self
            .launch_anchor
            .filter(|_| self.launch_anchor_matches())
            .ok_or("no configured launch anchor verified on this history")?;
        Ok(crate::launch_manifest::LaunchManifest::from_anchor(
            self.genesis,
            height,
            hash,
        ))
    }

    pub(super) fn launch_anchor_matches(&self) -> bool {
        self.launch_anchor.is_some() && self.launch_candidate() == self.launch_anchor
    }

    pub(super) fn check_launch_permission(&self) -> Result<()> {
        if self.config.anchored_launch && !self.launch_anchor_matches() {
            return Err("checkpoint finality awaits the common mined launch anchor".into());
        }
        Ok(())
    }

    pub(super) fn check_launch_prefix(&self) -> Result<()> {
        if let Some((h, _)) = self.launch_anchor {
            if (self.height() >= h || self.first_election_height().is_some())
                && !self.launch_anchor_matches()
            {
                return Err("mining history does not contain the configured first election".into());
            }
        }
        Ok(())
    }

    pub(super) fn check_sealed_launch_candidate(&self, state: &State) -> Result<()> {
        if let Some((height, hash)) = self.launch_anchor {
            if state.ledger.first_election.is_some_and(|e| e != height)
                || (*state.header.number() == height
                    && (state.header.hash() != hash || state.ledger.first_election != Some(height)))
            {
                return Err("mined candidate differs from the configured launch anchor".into());
            }
        }
        Ok(())
    }

    pub(super) fn load_trust(&mut self) -> Result<()> {
        match fs::read(self.directory.join("trusted-finalized.scale")) {
            Ok(bytes) => {
                let (genesis, h, hash) = <([u8; 32], u32, H256)>::decode_all(&mut &bytes[..])
                    .map_err(|e| e.to_string())?;
                if genesis != self.genesis || h == 0 {
                    return Err("invalid stored finalized checkpoint".into());
                }
                self.check_finalized_pin(h, hash)?;
                self.trusted = Some((h, hash));
                if self.height() != 0 {
                    self.verify_trust()?;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }

    pub fn trust_finalized(&mut self, h: u32, hash: H256) -> Result<()> {
        if h == 0 {
            return Err("use a non-genesis finalized checkpoint".into());
        }
        self.check_finalized_pin(h, hash)?;
        if self.trusted == Some((h, hash)) {
            return Ok(());
        }
        if self.trusted.is_some() {
            return Err("data directory is already pinned to another trusted checkpoint".into());
        }
        if self.height() != 0
            && (self.finalized() < h || self.header(h).map(|v| v.hash()) != Some(hash))
        {
            return Err("existing data does not verify the requested finalized checkpoint; use a fresh observer directory".into());
        }
        let temp = self.directory.join("trusted-finalized.tmp");
        let mut file = fs::File::create(&temp).map_err(|e| e.to_string())?;
        file.write_all(&(self.genesis, h, hash).encode())
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, self.directory.join("trusted-finalized.scale"))
            .map_err(|e| e.to_string())?;
        fs::File::open(&self.directory)
            .and_then(|d| d.sync_all())
            .map_err(|e| e.to_string())?;
        self.trusted = Some((h, hash));
        Ok(())
    }

    fn check_finalized_pin(&self, h: u32, hash: H256) -> Result<()> {
        if self
            .launch_anchor
            .is_some_and(|(at, expected)| at == h && expected != hash)
        {
            return Err(
                "trusted finalized hash conflicts with the launch anchor at this height".into(),
            );
        }
        Ok(())
    }

    pub fn awaiting_trust(&self) -> Option<(u32, H256)> {
        self.trusted
            .filter(|(height, _)| self.finalized() < *height)
    }

    pub(super) fn verify_trust(&self) -> Result<()> {
        if let Some((height, hash)) = self.trusted {
            if self.finalized() < height || self.header(height).map(|h| h.hash()) != Some(hash) {
                return Err("history does not prove the trusted finalized checkpoint".into());
            }
        }
        Ok(())
    }

    pub fn first_certificate_covering(&self, height: u32) -> u32 {
        if let Some((first, _)) = self.launch_anchor {
            let snapshot = first + (self.config.snapshot_height - self.config.bootstrap_height);
            let terminal = first + (self.config.pow_blocks - self.config.bootstrap_height);
            for h in [first + 2, snapshot, terminal] {
                if height <= h {
                    return h;
                }
            }
            return height;
        }
        if let Some(slots) = self.mining_slots() {
            for slot in slots {
                if height <= slot.height {
                    return slot.height;
                }
            }
        }
        height.max(self.config.pow_blocks + 1)
    }
}
