//! Optional localnet observations. Nothing here enters a ballot, packet or persisted state.
use super::{Instance, PeerId, Request};
use sp_core::H256;
use std::{sync::{Mutex, OnceLock}, time::{Instant, SystemTime, UNIX_EPOCH}};

const TARGET: &str = "silt::recovery";

pub(crate) fn wall_us() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros())
}

pub(super) fn active_view(instance: &Instance, view: u64) {
    if !log::log_enabled!(target: TARGET, log::Level::Debug) { return; }
    // Each process hosts one voter. Consecutive scheduler ticks observe the same view.
    static LAST: OnceLock<Mutex<Option<(Instance, u64)>>> = OnceLock::new();
    if let Ok(mut last) = LAST.get_or_init(|| Mutex::new(None)).lock() {
        if last.as_ref().is_some_and(|(i, v)| i == instance && *v == view) { return; }
        *last = Some((instance.clone(), view));
        log::debug!(target: TARGET, "event=view_observed height={} view={} unix_us={}", instance.height, view, wall_us());
    }
}

pub(super) fn accepted(request: &Request, source: &PeerId) {
    if !log::log_enabled!(target: TARGET, log::Level::Debug) { return; }
    let (phase, instance, view) = match request {
        Request::Wish(i, wish) => ("wish", i, wish.view),
        Request::Prepare { instance, view, .. } => ("prepare", instance, *view),
        Request::Commit { instance, prepared, .. } => ("commit", instance, prepared.view),
        // Receiving a Promise request alone doesn't authenticate its sender as an elected voter.
        _ => return,
    };
    log::debug!(target: TARGET, "event=peer_accepted height={} view={} phase={} peer={} unix_us={}",
                instance.height, view, phase, source, wall_us());
}

pub(super) fn exchange(event: &str, request: &Request, started: Option<Instant>, voters: usize) {
    if !log::log_enabled!(target: TARGET, log::Level::Debug) { return; }
    let (phase, instance, view, hash) = match request {
        Request::Promise(i, view) => ("promise", i, *view, H256::zero()),
        Request::Prepare { instance, view, candidate, .. } => ("prepare", instance, *view, H256(candidate.value.hash)),
        Request::Commit { instance, prepared, .. } => ("commit", instance, prepared.view, H256(prepared.value.hash)),
        _ => return,
    };
    log::debug!(target: TARGET, "event={} height={} view={} phase={} hash={:#x} voters={} elapsed_us={} unix_us={}",
                event, instance.height, view, phase, hash, voters,
                started.map_or(0, |s| s.elapsed().as_micros()), wall_us());
}

pub(super) fn start(request: &Request) -> Option<Instant> {
    if !log::log_enabled!(target: TARGET, log::Level::Debug) { return None; }
    let started = Instant::now();
    exchange("exchange_start", request, None, 0);
    Some(started)
}

fn monotonic_us() -> u128 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_micros()
}

// A height-only catch-up request learns its block hash from the response.
// Stamp the original request without emitting a log for every pending height.
pub(super) fn pull_start() -> Option<(u128, u128)> {
    log::log_enabled!(target: TARGET, log::Level::Debug).then(|| (wall_us(), monotonic_us()))
}

pub(super) fn pull_returned(
    started: Option<(u128, u128)>, path: &str, height: u64, hash: H256, peer: &PeerId, bytes: usize,
) {
    if let Some((wall, mono)) = started {
        log::debug!(target: TARGET, "event=observer_pull_requested height={} hash={:#x} path={} peer={} bytes={} unix_us={} mono_us={}",
                    height, hash, path, peer, bytes, wall, mono);
    }
}

pub(super) fn pull_packet(
    started: Option<(u128, u128)>, path: &str, height: u64, hash: H256, peer: &PeerId, bytes: usize,
) {
    if let Some((_, request_mono)) = started {
        log::debug!(target: TARGET, "event=observer_packet height={} hash={:#x} path={} peer={} bytes={} unix_us={} mono_us={} request_mono_us={}",
                    height, hash, path, peer, bytes, wall_us(), monotonic_us(), request_mono);
    }
}

pub(super) fn delivery(event: &str, path: &str, height: u64, hash: H256, peer: &PeerId, bytes: usize) {
    log::debug!(target: TARGET, "event={} height={} hash={:#x} path={} peer={} bytes={} unix_us={} mono_us={}",
                event, height, hash, path, peer, bytes, wall_us(), monotonic_us());
}

pub(crate) fn database_advanced(height: u32, hash: H256) {
    log::debug!(target: TARGET, "event=database_advanced height={} hash={:#x} unix_us={} mono_us={}",
                height, hash, wall_us(), monotonic_us());
}

pub(super) fn certified(height: u64, view: u64, hash: [u8; 32], started: Instant) {
    log::debug!(target: TARGET, "event=local_certified height={} view={} hash={:#x} elapsed_us={} unix_us={} mono_us={}",
                height, view, H256(hash), started.elapsed().as_micros(), wall_us(), monotonic_us());
}
