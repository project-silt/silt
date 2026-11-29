//! Candidate availability for an unresolved checkpoint. The typed aux index and
//! each body change in one client database transaction, including during cleanup.
use codec::{Decode, DecodeAll, Encode};
use sc_client_api::AuxStore;
use silt_consensus::{driver::Candidate, Proposal};
use std::sync::{Arc, Mutex};

const HEAD: &[u8] = b"silt-sdk/unfinalized-bodies/v1";
const PAGE: usize = 16;

#[derive(Encode, Decode)]
struct Head {
    height: u64,
    hash: [u8; 32],
}

#[derive(Encode, Decode)]
struct Entry {
    previous: Option<[u8; 32]>,
    body: Vec<u8>,
}

fn key(height: u64, hash: [u8; 32]) -> Vec<u8> {
    (b"silt-sdk/unfinalized-body/v1", height, hash).encode()
}

pub struct Retained<C> {
    db: Arc<C>,
    lock: Mutex<()>,
}

impl<C: AuxStore> Retained<C> {
    pub fn new(db: Arc<C>) -> Self {
        Self {
            db,
            lock: Mutex::new(()),
        }
    }

    fn read<T: DecodeAll>(&self, key: &[u8]) -> Result<Option<T>, String> {
        self.db
            .get_aux(key)
            .map_err(|e| e.to_string())?
            .map(|v| T::decode_all(&mut &v[..]).map_err(|e| e.to_string()))
            .transpose()
    }

    pub fn remember(&self, candidate: &Candidate) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|e| e.to_string())?;
        let value = &candidate.value;
        let key = key(value.height, value.hash);
        let head = self.read::<Head>(HEAD)?;
        if head.as_ref().is_some_and(|h| h.height != value.height) {
            return Err("waiting for cleanup of the previous finalized candidate set".into());
        }
        if let Some(existing) = self.read::<Entry>(&key)? {
            return if existing.body == candidate.body {
                Ok(())
            } else {
                Err("conflicting retained candidate body".into())
            };
        }
        let data = Entry {
            previous: head.map(|h| h.hash),
            body: candidate.body.clone(),
        }
        .encode();
        let head = Head {
            height: value.height,
            hash: value.hash,
        }
        .encode();
        self.db
            .insert_aux(
                &[(key.as_slice(), data.as_slice()), (HEAD, head.as_slice())],
                &[],
            )
            .map_err(|e| e.to_string())
    }

    pub fn load(&self, value: &Proposal) -> Result<Option<Vec<u8>>, String> {
        Ok(self
            .read::<Entry>(&key(value.height, value.hash))?
            .map(|e| e.body))
    }

    pub fn prune(&self, finalized: u32) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|e| e.to_string())?;
        let Some(head) = self.read::<Head>(HEAD)? else {
            return Ok(());
        };
        if head.height > u64::from(finalized) {
            return Ok(());
        }
        let mut hash = Some(head.hash);
        let mut deleted = vec![];
        for _ in 0..PAGE {
            let Some(value) = hash else { break };
            let k = key(head.height, value);
            hash = self
                .read::<Entry>(&k)?
                .ok_or("missing indexed candidate")?
                .previous;
            deleted.push(k);
        }
        let replacement = hash.map(|h| {
            Head {
                height: head.height,
                hash: h,
            }
            .encode()
        });
        if replacement.is_none() {
            deleted.push(HEAD.to_vec());
        }
        let deletes: Vec<_> = deleted.iter().map(Vec::as_slice).collect();
        let writes: Vec<_> = replacement
            .as_ref()
            .map(|v| (HEAD, v.as_slice()))
            .into_iter()
            .collect();
        self.db
            .insert_aux(&writes, &deletes)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Db(Mutex<BTreeMap<Vec<u8>, Vec<u8>>>);
    impl AuxStore for Db {
        fn insert_aux<
            'a,
            'b: 'a,
            'c: 'a,
            I: IntoIterator<Item = &'a (&'c [u8], &'c [u8])>,
            D: IntoIterator<Item = &'a &'b [u8]>,
        >(
            &self,
            inserts: I,
            deletes: D,
        ) -> sp_blockchain::Result<()> {
            let mut db = self.0.lock().unwrap();
            for &(k, v) in inserts {
                db.insert(k.to_vec(), v.to_vec());
            }
            for &k in deletes {
                db.remove(k);
            }
            Ok(())
        }
        fn get_aux(&self, key: &[u8]) -> sp_blockchain::Result<Option<Vec<u8>>> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
    }
    fn candidate(height: u64, id: u8) -> Candidate {
        Candidate {
            value: Proposal {
                genesis: [1; 32],
                parent: [2; 32],
                height,
                hash: [id; 32],
            },
            body: vec![id; 128],
        }
    }
    #[test]
    fn retain_through_restarts_and_prune_in_bounded_atomic_pages() {
        let db = Arc::new(Db::default());
        let c = Retained::new(db.clone());
        for id in 0..20 {
            c.remember(&candidate(32, id)).unwrap();
        }
        c.remember(&candidate(32, 19)).unwrap();
        c.prune(31).unwrap();
        let reopened = Retained::new(db.clone());
        assert_eq!(
            reopened.load(&candidate(32, 17).value).unwrap(),
            Some(vec![17; 128])
        );
        reopened.prune(32).unwrap();
        assert_eq!(db.0.lock().unwrap().len(), 5);
        assert!(reopened.remember(&candidate(33, 80)).is_err());
        Retained::new(db.clone()).prune(32).unwrap();
        assert!(db.0.lock().unwrap().is_empty());
        reopened.remember(&candidate(33, 80)).unwrap();
    }
}
