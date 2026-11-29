//! A single SQLite transaction publishes the canonical suffix, work evidence and pending actions.
use super::*;
use rusqlite::{params, Connection, OpenFlags};
use std::{cell::RefCell, io::Read};

const FILE: &str = "chain.scale";
const MAGIC: &[u8; 16] = b"SQLite format 3\0";
type Stored = (Vec<Envelope>, Option<BootstrapWork>, Vec<SignedTx>);
type SavedFields = (Vec<u8>, Option<Vec<u8>>, Vec<u8>, u32, Vec<u8>);

#[derive(Default)]
pub(super) struct Store(RefCell<Option<Connection>>);

fn sql(e: rusqlite::Error) -> String {
    format!("canonical database: {e}")
}

fn open(path: &Path, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let db = Connection::open_with_flags(path, flags).map_err(sql)?;
    db.execute_batch("PRAGMA synchronous=EXTRA; PRAGMA fullfsync=ON;")
        .map_err(sql)?;
    Ok(db)
}

fn decode<T: DecodeAll>(bytes: &[u8]) -> Result<T> {
    T::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())
}

// Following an indeterminate durable write the process must reopen and replay
// before signing, mining or serving another head.
pub(super) fn indeterminate<T>(result: std::result::Result<T, impl std::fmt::Display>) -> T {
    result.unwrap_or_else(|e| {
        eprintln!(
            "silt-node: durable chain or trust update uncertain: {e}; restart and replay required"
        );
        std::process::exit(1)
    })
}

impl Store {
    pub(super) fn install_observer_tip(&self, height: u32, hash: H256) -> Result<()> {
        let db = self.0.borrow();
        let changed=db.as_ref().ok_or("missing observer database")?.execute(
            "UPDATE chain_state SET height=?,tip=? WHERE id=1 AND height=0 AND NOT EXISTS (SELECT 1 FROM blocks)",
            params![height,hash.as_bytes()]).map_err(sql)?;
        if changed != 1 {
            return Err("assisted import needs a fresh observer database".into());
        }
        Ok(())
    }
    pub(super) fn load(
        &self,
        dir: &Path,
        genesis: [u8; 32],
        recovery: bool,
        base: u32,
        base_hash: H256,
    ) -> Result<Option<Stored>> {
        let path = dir.join(FILE);
        let mut file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        let mut magic = [0; 16];
        file.read_exact(&mut magic).map_err(|e| e.to_string())?;
        if &magic != MAGIC {
            if base != 0 {
                return Err("retained checkpoint requires its SQLite journal".into());
            }
            let data = fs::read(path).map_err(|e| e.to_string())?;
            let (id, blocks, proof) = if recovery {
                decode::<([u8; 32], Vec<Envelope>, Option<BootstrapWork>)>(&data)?
            } else {
                let (id, blocks) = decode::<([u8; 32], Vec<Envelope>)>(&data)?;
                (id, blocks, None)
            };
            if id != genesis {
                return Err("database belongs to a different genesis".into());
            }
            return Ok(Some((blocks, proof, vec![])));
        }
        let db = open(&path, false)?;
        let (id, proof, pending, height, tip): SavedFields = db
            .query_row(
                "SELECT genesis, work, pending, height, tip FROM chain_state WHERE id=1",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .map_err(sql)?;
        if id != genesis {
            return Err("database belongs to a different genesis".into());
        }
        let mut blocks = Vec::new();
        {
            let mut statement = db
                .prepare("SELECT height, envelope FROM blocks WHERE height > ? ORDER BY height")
                .map_err(sql)?;
            let mut rows = statement.query([base]).map_err(sql)?;
            while let Some(row) = rows.next().map_err(sql)? {
                let height: u32 = row.get(0).map_err(sql)?;
                let bytes: Vec<u8> = row.get(1).map_err(sql)?;
                let block: Envelope = decode(&bytes)?;
                if height as usize != base as usize + blocks.len() + 1
                    || *block.header.number() != height
                {
                    return Err("journal heights are not consecutive".into());
                }
                blocks.push(block);
            }
        }
        let last = blocks.last().map_or(base_hash.0, |b| b.header.hash().0);
        if base as usize + blocks.len() != height as usize || tip != last {
            return Err("canonical records do not match the saved tip".into());
        }
        *self.0.borrow_mut() = Some(db);
        Ok(Some((
            blocks,
            proof.as_deref().map(decode).transpose()?,
            decode(&pending)?,
        )))
    }

    pub(super) fn save(
        &self,
        chain: &Chain,
        prefix: usize,
        suffix: &[Envelope],
        pending: &[SignedTx],
        work_changed: bool,
    ) -> Result<()> {
        let mut handle = self.0.borrow_mut();
        let path = chain.directory.join(FILE);
        let stage = chain.directory.join("canonical-migration.sqlite");
        let create = handle.is_none();
        let mut staged = if create {
            Some(open(&stage, true)?)
        } else {
            None
        };
        let db = handle
            .as_mut()
            .or(staged.as_mut())
            .expect("one active database");
        let tip = suffix.last().map(|b| b.header.hash()).unwrap_or_else(|| {
            chain.states[prefix - chain.retention.base as usize]
                .header
                .hash()
        });
        let height = prefix + suffix.len();
        let tx = db.transaction().map_err(sql)?;
        if create {
            tx.execute_batch("DROP TABLE IF EXISTS blocks; DROP TABLE IF EXISTS chain_state;
                CREATE TABLE blocks(height INTEGER PRIMARY KEY, envelope BLOB NOT NULL);
                CREATE TABLE chain_state(id INTEGER PRIMARY KEY CHECK(id=1), genesis BLOB NOT NULL, work BLOB, pending BLOB NOT NULL, height INTEGER NOT NULL, tip BLOB NOT NULL);").map_err(sql)?;
            tx.execute(
                "INSERT INTO chain_state VALUES(1, ?, NULL, ?, ?, ?)",
                params![
                    chain.genesis.as_slice(),
                    pending.encode(),
                    height as i64,
                    tip.as_bytes()
                ],
            )
            .map_err(sql)?;
        } else {
            tx.execute("DELETE FROM blocks WHERE height > ?", [prefix as i64])
                .map_err(sql)?;
            tx.execute(
                "UPDATE chain_state SET pending=?,height=?,tip=? WHERE id=1",
                params![pending.encode(), height as i64, tip.as_bytes()],
            )
            .map_err(sql)?;
        }
        {
            let mut insert = tx
                .prepare("INSERT INTO blocks(height,envelope) VALUES(?,?)")
                .map_err(sql)?;
            let migrated = if create {
                &chain.blocks[..prefix]
            } else {
                &[][..]
            };
            for b in migrated.iter().chain(suffix) {
                insert
                    .execute(params![*b.header.number(), b.encode()])
                    .map_err(sql)?;
            }
        }
        if create || work_changed {
            tx.execute(
                "UPDATE chain_state SET work=? WHERE id=1",
                [chain.retained_work.as_ref().map(Encode::encode)],
            )
            .map_err(sql)?;
        }
        indeterminate(tx.commit());
        if create {
            drop(staged);
            if path.exists() {
                let backup = chain.directory.join("chain.scale.legacy");
                if !backup.exists() {
                    fs::hard_link(&path, &backup).map_err(|e| e.to_string())?;
                }
            }
            fs::rename(stage, &path).map_err(|e| e.to_string())?;
            indeterminate(fs::File::open(&chain.directory).and_then(|dir| dir.sync_all()));
            *handle = Some(indeterminate(open(&path, false)));
        }
        Ok(())
    }
}

impl Store {
    pub(super) fn discard_prefix(&self, height: u32, initial: bool) -> Result<()> {
        let db = self.0.borrow();
        let db = db.as_ref().ok_or("missing canonical database")?;
        db.execute("DELETE FROM blocks WHERE height <= ?", [height])
            .map_err(sql)?;
        // Old archive databases can have a large historical high-water mark.
        // SQLite reuses those pages on later bounded rotations.
        if initial {
            db.execute_batch("VACUUM").map_err(sql)?;
        }
        Ok(())
    }
}
