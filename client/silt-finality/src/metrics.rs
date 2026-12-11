//! Prometheus counters: `silt_finality_gossip_bytes_total{direction, kind}`,
//! `silt_finality_rounds_total`, `silt_finality_finalized_height`, `silt_finality_lag_blocks`
//! (best minus finalized) and `silt_finality_stalled` (1 while finality waits for a missing
//! finality state, R8-L2). Totals are also kept in
//! plain atomics so simulations and RPC can read them without a registry.

use parking_lot::Mutex;
use std::{collections::BTreeMap, sync::Arc};
use substrate_prometheus_endpoint::{
    CounterVec, Gauge, Opts, PrometheusError, Registry, U64, register,
};

#[derive(Clone, Default)]
pub struct Metrics {
    prom: Option<Prom>,
    totals: Arc<Mutex<BTreeMap<(&'static str, &'static str), u64>>>,
    rounds: Arc<Mutex<u64>>,
}

#[derive(Clone)]
struct Prom {
    bytes: CounterVec<U64>,
    rounds: substrate_prometheus_endpoint::Counter<U64>,
    finalized: Gauge<U64>,
    lag: Gauge<U64>,
    stalled: Gauge<U64>,
}

impl Metrics {
    pub fn new(registry: Option<&Registry>) -> Result<Self, PrometheusError> {
        let prom = match registry {
            Some(r) => Some(Prom {
                bytes: register(
                    CounterVec::new(
                        Opts::new("silt_finality_gossip_bytes_total", "Silt finality gossip bytes"),
                        &["direction", "kind"],
                    )?,
                    r,
                )?,
                rounds: register(
                    substrate_prometheus_endpoint::Counter::new(
                        "silt_finality_rounds_total",
                        "Silt finality rounds completed",
                    )?,
                    r,
                )?,
                finalized: register(
                    Gauge::new("silt_finality_finalized_height", "Last block finalized by Silt finality")?,
                    r,
                )?,
                lag: register(Gauge::new("silt_finality_lag_blocks", "Best block minus finalized block")?, r)?,
                stalled: register(
                    Gauge::new("silt_finality_stalled", "1 while finality waits for a missing finality state")?,
                    r,
                )?,
            }),
            None => None,
        };
        Ok(Self { prom, ..Default::default() })
    }

    pub fn bytes(&self, direction: &'static str, kind: &'static str, n: usize) {
        if let Some(p) = &self.prom {
            p.bytes.with_label_values(&[direction, kind]).inc_by(n as u64);
        }
        *self.totals.lock().entry((direction, kind)).or_default() += n as u64;
    }

    pub fn round_completed(&self) {
        if let Some(p) = &self.prom {
            p.rounds.inc();
        }
        *self.rounds.lock() += 1;
    }

    pub fn finalized(&self, n: u32) {
        if let Some(p) = &self.prom {
            p.finalized.set(u64::from(n));
        }
    }

    pub fn lag(&self, blocks: u32) {
        if let Some(p) = &self.prom {
            p.lag.set(u64::from(blocks));
        }
    }

    pub fn stalled(&self, on: bool) {
        if let Some(p) = &self.prom {
            p.stalled.set(u64::from(on));
        }
    }

    pub fn totals(&self) -> BTreeMap<(&'static str, &'static str), u64> {
        self.totals.lock().clone()
    }

    pub fn rounds(&self) -> u64 {
        *self.rounds.lock()
    }
}
