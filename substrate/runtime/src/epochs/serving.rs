//! Additional endpoint records are keyed by the same stable operator as the
//! historical axon record. Rotation and retirement clear all advertised data.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct MetricsEndpoint {
    pub version: u32,
    pub ip_type: u8,
    pub ip: [u8; 16],
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Certificate {
    pub algorithm: u8,
    pub public_key: BoundedVec<u8, ConstU32<64>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct View {
    pub axon: Option<(u32, discovery::Endpoint)>,
    pub certificate: Option<Certificate>,
    pub prometheus: Option<(u32, MetricsEndpoint)>,
    pub rate_limit: u64,
}

#[cfg(feature = "serving-v36")]
mod active {
    use super::*;

    #[frame_support::storage_alias]
    type Certificates = StorageDoubleMap<
        SiltDiscovery,
        Blake2_128Concat,
        AssetId,
        Blake2_128Concat,
        Account,
        Certificate,
    >;
    #[frame_support::storage_alias]
    type Prometheus = StorageDoubleMap<
        SiltDiscovery,
        Blake2_128Concat,
        AssetId,
        Blake2_128Concat,
        Account,
        (u32, MetricsEndpoint),
    >;
    #[frame_support::storage_alias]
    type ServingLimits = StorageMap<SiltDiscovery, Blake2_128Concat, AssetId, (u64, u32)>;

    const DEFAULT_SERVING_BLOCKS: u64 = 50;
    const ADMIN_FREEZE_BLOCKS: u64 = 10;
    const OWNER_RATE_TEMPOS: u64 = 2;

    fn limit(asset: &AssetId) -> u64 {
        ServingLimits::get(asset).map_or(DEFAULT_SERVING_BLOCKS, |(blocks, _)| blocks)
    }

    pub fn subnet_limit(asset: &AssetId) -> Option<u64> {
        subnets::exists(asset).then(|| limit(asset))
    }

    pub(in crate::epochs) fn check_interval(
        asset: &AssetId,
        previous: Option<u32>,
        height: u32,
    ) -> Result<()> {
        if previous.is_some_and(|before| {
            before != 0 && u64::from(height.saturating_sub(before)) < limit(asset)
        }) {
            return Err("subnet serving rate limit has not elapsed".into());
        }
        Ok(())
    }

    pub(in crate::epochs) fn publish_tls(
        asset: &AssetId,
        operator: &Account,
        height: u32,
        endpoint: &discovery::Endpoint,
        certificate: &[u8],
    ) -> Result<()> {
        discovery::serve(asset, operator, height, endpoint)?;
        // Upstream updates a valid axon even if its optional compact certificate
        // cannot be decoded. Plain serve and reset likewise preserve the old key.
        if let Some((&algorithm, key)) = certificate.split_first() {
            if key.len() <= 64 {
                let public_key = BoundedVec::truncate_from(key.to_vec());
                Certificates::insert(
                    asset,
                    operator,
                    Certificate {
                        algorithm,
                        public_key,
                    },
                );
            }
        }
        Ok(())
    }

    pub(in crate::epochs) fn publish_metrics(
        asset: &AssetId,
        operator: &Account,
        height: u32,
        endpoint: &MetricsEndpoint,
    ) -> Result<()> {
        discovery::validate_ip_port(endpoint.ip_type, &endpoint.ip, endpoint.port, false)?;
        check_interval(
            asset,
            Prometheus::get(asset, operator).map(|(block, _)| block),
            height,
        )?;
        Prometheus::insert(asset, operator, (height, endpoint));
        Ok(())
    }

    pub(in crate::epochs) fn configure(
        asset: &AssetId,
        s: &State,
        actor: &Account,
        version: u32,
        blocks: u64,
        height: u32,
    ) -> Result<()> {
        authorize_weights_change(asset, actor, s, version)?;
        let tempo = u64::from(s.config.tempo);
        let last = ServingLimits::get(asset).map_or(0, |(_, last)| last);
        if last != 0 && u64::from(height.saturating_sub(last)) < tempo * OWNER_RATE_TEMPOS {
            return Err("owner endpoint policy change is rate limited".into());
        }
        // Dormant owner-started networks have no scheduled settlement. Project
        // their first automatic boundary from the same registration/netuid grid.
        let remaining = if let Some(due) = NextClose::get(asset) {
            u64::from(due.saturating_sub(height))
        } else {
            let net = subnets::get(asset).ok_or("unknown subnet")?;
            let netuid = subnets::Netuids::get(asset).ok_or("unknown netuid")?;
            let anchor = u64::from(net.born).saturating_sub(netuid % tempo);
            tempo - (u64::from(height).saturating_sub(anchor) % tempo)
        };
        if remaining < ADMIN_FREEZE_BLOCKS {
            return Err(
                "endpoint policy cannot change during the epoch admin freeze window".into(),
            );
        }
        subnets::apply_epoch_config(asset, version, s.config)?;
        ServingLimits::insert(asset, (blocks, height));
        Ok(())
    }

    pub fn read(asset: &AssetId, hotkey: &Account) -> Option<View> {
        let operator = signing_operator(asset, hotkey).ok()?;
        if !enrolled(asset, hotkey) || operator_roles(asset, &operator).1 != Some(*hotkey) {
            return None;
        }
        Some(View {
            axon: discovery::Axons::get(asset, operator),
            certificate: Certificates::get(asset, operator),
            prometheus: Prometheus::get(asset, operator),
            rate_limit: limit(asset),
        })
    }

    pub(in crate::epochs) fn remove(asset: &AssetId, operator: &Account) {
        Certificates::remove(asset, operator);
        Prometheus::remove(asset, operator);
    }
}

#[cfg(feature = "serving-v36")]
pub use active::{read, subnet_limit};
#[cfg(feature = "serving-v36")]
pub(super) use active::{check_interval, configure, publish_metrics, publish_tls, remove};

#[cfg(all(test, feature = "serving-v36"))]
mod tests {
    use super::*;
    use crate::holder::{self, Answer, Query};
    use crate::subnets::SubnetCall;

    const COLD: Account = [41; 32];
    const HOT: Account = [42; 32];
    const OTHER: Account = [43; 32];

    fn network() -> AssetId {
        crate::add_balance(&COLD, 10 * subnets::GRAIN_UNIT).unwrap();
        subnets::dispatch(
            &COLD,
            &[0; 32],
            20,
            &SubnetCall::RegisterNetwork {
                hotkey: HOT,
                max_burn: subnets::GRAIN_UNIT,
            },
        )
        .unwrap();
        subnets::Symbols::get(1).unwrap()
    }

    fn axon(ip: u128, port: u16) -> discovery::Endpoint {
        discovery::Endpoint {
            version: 1,
            ip_type: 4,
            ip: ip.to_be_bytes(),
            port,
            protocol: 4,
        }
    }

    fn tls(asset: &AssetId, endpoint: discovery::Endpoint, certificate: Vec<u8>) -> EpochCall {
        EpochCall::ServeAxonTls {
            asset: asset.clone(),
            endpoint,
            certificate,
        }
    }

    fn metrics(asset: &AssetId, version: u32, ip_type: u8, ip: u128, port: u16) -> EpochCall {
        EpochCall::ServePrometheus {
            asset: asset.clone(),
            version,
            ip_type,
            ip: ip.to_be_bytes(),
            port,
        }
    }

    #[test]
    fn publish_reset_and_readback_preserve_separate_certificates_and_metrics() {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = network();
            let address = 0xc0000201;
            let ip6 = 0x20010db8000000000000000000000001;
            let publish = tls(&asset, axon(address, 8091), vec![3, 8, 12]);
            let telemetry = metrics(&asset, 9, 6, ip6, 9100);
            let read_hot = || read(&asset, &HOT).unwrap();
            assert_eq!(read_hot().rate_limit, 50);
            for wrong_signer in [COLD, OTHER] {
                assert!(dispatch(&wrong_signer, 21, &publish).is_err());
                assert!(read(&asset, &wrong_signer).is_none());
            }
            dispatch(&HOT, 21, &publish).unwrap();
            // First publish of each endpoint class has its own clock.
            dispatch(&HOT, 21, &telemetry).unwrap();
            let old = read_hot();
            assert_eq!(old.axon, Some((21, axon(address, 8091))));
            assert_eq!(old.prometheus.as_ref().unwrap().1.ip, ip6.to_be_bytes());
            let cert = old.certificate.clone().unwrap();
            assert_eq!(
                (cert.algorithm, cert.public_key.as_slice()),
                (3, &[8, 12][..])
            );
            let reset = discovery::Endpoint {
                version: 0,
                ..axon(0, 1)
            };
            let reset_call = EpochCall::ServeAxon {
                asset: asset.clone(),
                endpoint: reset.clone(),
            };
            assert!(dispatch(&HOT, 70, &reset_call).is_err());
            assert!(dispatch(&HOT, 70, &telemetry).is_err());
            assert_eq!(read_hot(), old);
            dispatch(&HOT, 71, &reset_call).unwrap();
            assert_eq!(read_hot().axon, Some((71, reset)));
            assert_eq!(read_hot().certificate, Some(cert.clone()));
            assert_eq!(read_hot().prometheus, old.prometheus);
            // A malformed optional certificate is ignored upstream. The
            // valid axon update still succeeds and keeps its last valid key.
            for (height, invalid) in [(121, vec![]), (171, vec![4; 66])] {
                dispatch(&HOT, height, &tls(&asset, axon(address, 9091), invalid)).unwrap();
                assert_eq!(read_hot().axon, Some((height, axon(address, 9091))));
                assert_eq!(read_hot().certificate, Some(cert.clone()));
            }
            assert_eq!(
                holder::execute(Query::Serving {
                    asset: asset.clone(),
                    hotkey: HOT
                }),
                Answer::Serving(Some(read_hot()))
            );
            assert_eq!(
                Query::Serving {
                    asset: asset.clone(),
                    hotkey: HOT
                }
                .encode()[0],
                105
            );
            for invalid in [
                metrics(&asset, 1, 4, 0, 1),
                metrics(&asset, 1, 6, 1, 1),
                metrics(&asset, 1, 4, 0x7f000001, 1),
                metrics(&asset, 1, 4, u64::MAX.into(), 1),
                metrics(&asset, 1, 6, u128::MAX, 1),
                metrics(&asset, 1, 8, address, 1),
                metrics(&asset, 1, 4, address, 0),
            ] {
                assert!(dispatch(&HOT, 171, &invalid).is_err());
                assert_eq!(read_hot().prometheus, old.prometheus);
            }
            // Rotation clears the endpoints of the previous active hotkey.
            let operator = operator_for(&asset, &HOT);
            dispatch(
                &COLD,
                172,
                &EpochCall::PrepareHotkey {
                    asset: asset.clone(),
                    hotkey: OTHER,
                    operator: Some(operator),
                },
            )
            .unwrap();
            dispatch(
                &OTHER,
                173,
                &EpochCall::AcceptHotkey {
                    asset: asset.clone(),
                    coldkey: COLD,
                },
            )
            .unwrap();
            assert!(read(&asset, &HOT).is_none());
            let new = read(&asset, &OTHER).unwrap();
            assert_eq!(
                (new.axon, new.certificate, new.prometheus),
                (None, None, None)
            );
            assert!(dispatch(&HOT, 222, &publish).is_err());
        });
    }

    #[test]
    fn per_subnet_limit_checked_only_by_owner_and_respects_both_windows() {
        sp_io::TestExternalities::default().execute_with(|| {
            let asset = network();
            assert_eq!(holder::execute(Query::SubnetServingRateLimit {asset: b"ABSENT".to_vec().try_into().unwrap()}),
                Answer::SubnetServingRateLimit(None));
            let rate = || holder::execute(Query::SubnetServingRateLimit {asset: asset.clone()});
            assert_eq!(rate(), Answer::SubnetServingRateLimit(Some(50)));
            let setter = |version, blocks| EpochCall::SetServingRateLimit {
                asset: asset.clone(),
                version,
                blocks,
            };
            assert!(dispatch(&HOT, 22, &setter(1, 10)).is_err());
            dispatch(&COLD, 22, &setter(1, 10)).unwrap();
            assert_eq!(rate(), Answer::SubnetServingRateLimit(Some(10)));
            assert_eq!(read(&asset, &HOT).unwrap().rate_limit, 10);
            let update = tls(&asset, axon(0xc0000202, 8091), vec![2; 65]);
            dispatch(&HOT, 22, &update).unwrap();
            assert!(dispatch(&HOT, 31, &update).is_err());
            dispatch(&HOT, 32, &update).unwrap();
            assert_eq!(
                read(&asset, &HOT)
                    .unwrap()
                    .certificate
                    .unwrap()
                    .public_key
                    .len(),
                64
            );
            assert!(dispatch(&COLD, 741, &setter(2, 0)).is_err()); // two tempos have not elapsed
                                                                   // Next staggered boundary (registration 20, netuid 1) is 1099.
            assert!(dispatch(&COLD, 1090, &setter(2, 0)).is_err()); // nine blocks ahead
            dispatch(&COLD, 1100, &setter(2, 0)).unwrap();
            dispatch(&HOT, 1100, &update).unwrap();
            dispatch(&HOT, 1100, &update).unwrap();
        });
    }
}
