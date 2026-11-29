//! Schedule wish exchange on the historical HTTP transport.
use super::*;
use silt_consensus::driver::ViewClock;
use std::{
    ops::{Deref, DerefMut},
    path::Path,
};
const GOSSIP_INTERVAL: Duration = Duration::from_millis(450);

pub struct BallotClock {
    inner: ViewClock,
    last_gossip: Option<(u64, Instant)>,
    pending: BTreeSet<http::Peer>,
}
impl Deref for BallotClock {
    type Target = ViewClock;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl DerefMut for BallotClock {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}
impl BallotClock {
    pub fn current<'a>(
        slot: &'a mut Option<Self>,
        instance: &Instance,
        floor: u64,
        signer: Option<&silt_consensus::Signer>,
        directory: &Path,
    ) -> Result<&'a mut Self> {
        if slot.as_ref().is_none_or(|s| &s.instance != instance) {
            let mut clock = None;
            ViewClock::current(&mut clock, instance, floor, signer, directory)?;
            *slot = Some(Self {
                inner: clock.expect("initialized view"),
                last_gossip: None,
                pending: BTreeSet::new(),
            });
        }
        Ok(slot.as_mut().expect("initialized ballot"))
    }
    pub fn send_to(&mut self, peers: &[http::Peer]) -> Vec<http::Peer> {
        let Some(view) = self.own.as_ref().map(|wish| wish.view) else {
            return vec![];
        };
        if self
            .last_gossip
            .is_some_and(|(sent_view, time)| sent_view == view && time.elapsed() < GOSSIP_INTERVAL)
        {
            return vec![];
        }
        self.last_gossip = Some((view, Instant::now()));
        peers
            .iter()
            .copied()
            .filter(|p| self.pending.insert(*p))
            .collect()
    }
}

pub fn exchange(
    shared: &Shared,
    instance: &Instance,
    wish: Option<checkpoint::Wish>,
    ports: Vec<http::Peer>,
) {
    let Some(wish) = wish else {
        return;
    };
    let bytes = Arc::new(
        Request::ExchangeWish {
            instance: instance.clone(),
            wish,
        }
        .encode(),
    );
    for port in ports {
        let bytes = Arc::clone(&bytes);
        let node = Arc::clone(shared);
        let instance = instance.clone();
        thread::spawn(move || {
            let reply = http::post(port, "/checkpoint/ballot", &bytes).and_then(|v| {
                if v.is_null() {
                    Ok(None)
                } else {
                    decode::<checkpoint::Wish>(&v).map(Some)
                }
            });
            let mut node = lock(&node);
            let node = &mut *node;
            if let Some(clock) = node
                .checkpoint_started
                .as_mut()
                .filter(|c| c.instance == instance)
            {
                clock.pending.remove(&port);
                if let (Ok(Some(wish)), Ok(committee)) = (reply, node.chain.electorate()) {
                    let _ = clock.receive(&wish, &committee);
                }
            }
        });
    }
}
