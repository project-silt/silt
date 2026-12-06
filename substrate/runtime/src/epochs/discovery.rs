//! Public data for a subnet's participants. Endpoints are advertisements;
//! publishing one does not attest that the miner is online.
use super::*;

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Endpoint {
    pub version: u32,
    pub ip_type: u8,
    /// Network-order octets. IPv4 occupies the final four bytes.
    pub ip: [u8; 16],
    pub port: u16,
    pub protocol: u8,
}

#[frame_support::storage_alias]
pub(super) type Axons = StorageDoubleMap<
    SiltDiscovery,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Account,
    (u32, Endpoint),
>;

#[frame_support::storage_alias]
pub(super) type LastScores =
    StorageMap<SiltDiscovery, Blake2_128Concat, AssetId, Roster<(u64, u64)>>;

#[derive(Clone, Default, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Metrics {
    pub emission: u64,
    pub incentive: u16,
    pub dividends: u16,
    pub validator_trust: u16,
}

#[frame_support::storage_alias]
pub(super) type LastMetrics = StorageMap<SiltDiscovery, Blake2_128Concat, AssetId, Roster<Metrics>>;

pub type MetricRows = Vec<(u16, Option<Metrics>)>;

pub fn metrics(asset: &AssetId) -> Option<MetricRows> {
    let epoch = state(asset)?;
    let last = LastMetrics::get(asset);
    Some(epoch.members.iter().enumerate().filter_map(|(uid, slot)| {
        let member = slot.as_ref()?;
        let settled = epoch.last.as_ref().is_some_and(|receipt| member.registered < receipt.through);
        let value = if settled {
            // A pre-upgrade epoch may have receipts but lack display scores.
            last.as_ref().and_then(|rows| rows.get(uid).cloned())
        } else {
            Some(Metrics::default())
        };
        Some((uid as u16, value))
    }).collect())
}

pub(super) fn serve(
    asset: &AssetId,
    actor: &Account,
    height: u32,
    endpoint: &Endpoint,
) -> Result<()> {
    validate_ip_port(endpoint.ip_type, &endpoint.ip, endpoint.port, true)
        .map_err(|_| String::from("invalid axon IP address or port"))?;
    #[cfg(feature = "serving-v36")]
    serving::check_interval(asset, Axons::get(asset, actor).map(|(block, _)| block), height)?;
    Axons::insert(asset, actor, (height, endpoint));
    Ok(())
}

pub(super) fn validate_ip_port(ip_type: u8, ip: &[u8; 16], port: u16, allow_zero: bool) -> Result<()> {
    let address = u128::from_be_bytes(*ip);
    let valid = match ip_type {
        4 => address < u128::from(u32::MAX) && address != 0x7f000001,
        6 => address != u128::MAX && address != 1,
        _ => false,
    };
    if !valid || port == 0 || (!allow_zero && address == 0) {
        return Err("invalid endpoint IP address or port".into());
    }
    Ok(())
}

pub(super) fn remove(asset: &AssetId, actor: &Account) {
    Axons::remove(asset, actor);
    #[cfg(feature = "serving-v36")]
    serving::remove(asset, actor);
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Neuron {
    pub uid: u16,
    pub account: Account,
    pub stake: u64,
    pub axon: Option<(u32, Endpoint)>,
    /// Shares of all miner and dividend scores, expressed as Q32 fractions.
    pub scores: Option<(u64, u64)>,
    pub hotkey: Account,
    pub coldkey: Account,
    pub hot_public: Option<Account>,
    pub cold_public: Option<Account>,
}

pub fn neurons(asset: &AssetId) -> Option<Vec<Neuron>> {
    let epoch = state(asset)?;
    let scores = LastScores::get(asset);
    Some(
        epoch
            .members
            .iter()
            .enumerate()
            .filter_map(|(uid, slot)| {
                let member = slot.as_ref()?;
                let (coldkey, hotkey) = operator_roles(asset, &member.account);
                let hotkey = hotkey?;
                Some(Neuron {
                    uid: uid as u16,
                    account: member.account,
                    hotkey,
                    coldkey,
                    hot_public: crate::account_auth::sr25519_public(&hotkey),
                    cold_public: crate::account_auth::sr25519_public(&coldkey),
                    stake: delegation::validator(asset, &member.account).map_or(0, |v| v.stake),
                    axon: Axons::get(asset, member.account),
                    scores: epoch
                        .last
                        .as_ref()
                        .filter(|p| member.registered < p.through)
                        .and_then(|_| scores.as_ref()?.get(uid).copied()),
                })
            })
            .collect(),
    )
}
