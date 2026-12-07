//! Children borrow scoring weight on a single subnet. Principal stays with the parent pool.
use super::*;
use alloc::collections::BTreeMap;

pub type Links = BoundedVec<(u64, Account), ConstU32<5>>;
#[derive(Default, Debug, Clone, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Family {
    pub children: Links,
    pub take: u16,
}
type Families = BoundedBTreeMap<Account, Family, ConstU32<{ MAX_NULL_UIDS as u32 }>>;
#[frame_support::storage_alias]
type FamiliesNow = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Families, ValueQuery>;
#[frame_support::storage_alias]
type FamiliesNext = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, Families>;
#[frame_support::storage_alias]
type EdgeCount = StorageMap<SiltEpochs, Blake2_128Concat, AssetId, u16, ValueQuery>;

pub(crate) fn pending_update(asset: &AssetId) -> bool {
    FamiliesNext::contains_key(asset)
}
pub(crate) fn edge_count(asset: &AssetId) -> u16 {
    EdgeCount::get(asset)
}

pub fn family(asset: &AssetId, operator: &Account) -> (Family, Option<Family>) {
    let id = operator_for(asset, operator);
    (
        FamiliesNow::get(asset)
            .get(&id)
            .cloned()
            .unwrap_or_default(),
        FamiliesNext::get(asset).map(|f| f.get(&id).cloned().unwrap_or_default()),
    )
}

pub(super) fn configure(
    asset: &AssetId,
    s: &State,
    actor: &Account,
    hot: &Account,
    links: Option<&Links>,
    take: Option<u16>,
) -> Result<()> {
    let id = operator_for(asset, hot);
    let roles = operator_roles(asset, &id);
    let enrolled = |target: &Account| s.members.iter().flatten().any(|m| &m.account == target);
    if roles.0 != *actor || (roles.1 != Some(*hot) && id != *hot) || !enrolled(&id) {
        return Err("registered operator and its custody signature required".into());
    }
    // Queue the complete proposed graph. Competing changes see each other before activation.
    let mut next = FamiliesNext::get(asset).unwrap_or_else(|| FamiliesNow::get(asset));
    let mut entry = next.get(&id).cloned().unwrap_or_default();
    if let Some(links) = links {
        let mut total = 0u64;
        let mut canonical = Links::default();
        for (fraction, child_hot) in links {
            let child = operator_for(asset, child_hot);
            let active = operator_roles(asset, &child).1;
            if *fraction == 0
                || child == id
                || !enrolled(&child)
                || (active != Some(*child_hot) && child != *child_hot)
                || canonical.iter().any(|(_, c)| *c == child)
                || next
                    .get(&child)
                    .is_some_and(|f| f.children.iter().any(|(_, c)| *c == id))
            {
                return Err("invalid child hotkey, duplicate or reciprocal delegation".into());
            }
            let other_parents = next
                .iter()
                .filter(|(p, f)| **p != id && f.children.iter().any(|(_, c)| *c == child))
                .count();
            if other_parents >= 100 {
                return Err("child already has one hundred parents".into());
            }
            total = total
                .checked_add(*fraction)
                .ok_or("child proportions exceed full stake")?;
            canonical
                .try_push((*fraction, child))
                .map_err(|_| "at most five children")?;
        }
        entry.children = canonical;
    }
    if let Some(t) = take {
        entry.take = t;
    }
    if entry == Family::default() {
        next.remove(&id);
    } else {
        next.try_insert(id, entry)
            .map_err(|_| "childkey graph is full")?;
    }
    FamiliesNext::insert(asset, next);
    Ok(())
}

fn store(asset: &AssetId, graph: Families) {
    let n = graph.values().map(|f| f.children.len() as u16).sum::<u16>();
    if n == 0 {
        EdgeCount::remove(asset);
    } else {
        EdgeCount::insert(asset, n);
    }
    if graph.is_empty() {
        FamiliesNow::remove(asset);
    } else {
        FamiliesNow::insert(asset, graph);
    }
}
pub(super) fn advance(asset: &AssetId) -> bool {
    if let Some(next) = FamiliesNext::take(asset) {
        store(asset, next);
        true
    } else {
        false
    }
}
pub(super) fn forget(asset: &AssetId, id: &Account) {
    fn prune(graph: &mut Families, id: &Account) {
        graph.remove(id);
        graph.retain(|_, f| {
            f.children.retain(|(_, c)| c != id);
            *f != Family::default()
        });
    }
    if FamiliesNow::contains_key(asset) {
        let mut graph = FamiliesNow::get(asset);
        prune(&mut graph, id);
        store(asset, graph);
    }
    FamiliesNext::mutate_exists(asset, |g| {
        if let Some(g) = g {
            prune(g, id);
        }
    });
}
pub(super) fn deactivate(asset: &AssetId) {
    FamiliesNow::remove(asset);
    FamiliesNext::remove(asset);
    EdgeCount::remove(asset);
}

/// Only each parent's own alpha stake may be passed on. Incoming weight cannot compound through a chain.
pub(super) struct Allocation {
    pub effective: Vec<u64>,
    // Contributions from a parent to a child, denominated in alpha stake grains.
    incoming: Vec<Vec<(usize, u64)>>,
    takes: Vec<u16>,
}
impl Allocation {
    pub(super) fn new(asset: &AssetId, s: &State, own: Vec<u64>) -> Self {
        let mut effective = own.clone();
        let mut incoming = vec![Vec::new(); own.len()];
        let mut takes = vec![0; own.len()];
        if EdgeCount::get(asset) != 0 {
            let ids: BTreeMap<_, _> = s
                .members
                .iter()
                .enumerate()
                .filter_map(|(i, m)| Some((m.as_ref()?.account, i)))
                .collect();
            for (parent, f) in FamiliesNow::get(asset).iter() {
                let Some(&p) = ids.get(parent) else { continue };
                takes[p] = f.take;
                for (prop, child) in &f.children {
                    let Some(&c) = ids.get(child) else { continue };
                    let st =
                        ((u128::from(own[p]) * u128::from(*prop)) / u128::from(u64::MAX)) as u64;
                    effective[p] -= st;
                    effective[c] += st;
                    if st != 0 {
                        incoming[c].push((p, st));
                    }
                }
            }
        }
        Self {
            effective,
            incoming,
            takes,
        }
    }
    // Divide the original scoring dividend once; keep fractional grains at the earning child.
    pub(super) fn distribute(&self, gross: &[u64]) -> Vec<u64> {
        let mut paid = gross.to_vec();
        for (child, parents) in self.incoming.iter().enumerate() {
            for &(parent, weight) in parents {
                let share = u128::from(gross[child]) * u128::from(weight)
                    / u128::from(self.effective[child]);
                let net = (share * u128::from(u16::MAX - self.takes[child]) / u128::from(u16::MAX))
                    as u64;
                paid[child] -= net;
                paid[parent] += net;
            }
        }
        paid
    }
}
