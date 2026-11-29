//! A stake-weighted view synchronizer inspired by FastSync (DISC 2020).
//! Only signed committee wishes determine the logical view. Local monotonic
//! timeouts request progress; no validator ever compares clocks with a peer.
use super::*;
use checkpoint::{Wish, FIRST_LOGICAL_VIEW};
use std::collections::BTreeMap;
use std::path::Path;

const GOSSIP_INTERVAL: Duration = Duration::from_millis(450);

pub struct BallotClock {
    pub instance: Instance,
    pub view: u64,
    pub own: Option<Wish>,
    seen: BTreeMap<Account, u64>,
    entered: Instant,
    timeout: Duration,
    last_gossip: Option<Instant>,
    pending: BTreeSet<http::Peer>,
}

impl BallotClock {
    pub fn current<'a>(
        slot: &'a mut Option<Self>,
        instance: &Instance,
        floor: u64,
        signer: Option<&silt_consensus::Signer>,
        directory: &Path,
    ) -> Result<&'a mut Self> {
        if slot
            .as_ref()
            .is_none_or(|state| &state.instance != instance)
        {
            let view = if floor >= FIRST_LOGICAL_VIEW {
                floor
            } else {
                0
            };
            let mut state = Self {
                instance: instance.clone(),
                view,
                own: None,
                seen: BTreeMap::new(),
                entered: Instant::now(),
                timeout: if view == 0 {
                    INITIAL_WINDOW
                } else {
                    Duration::from_secs(VIEW_SECONDS)
                },
                last_gossip: None,
                pending: BTreeSet::new(),
            };
            if let Some(signer) = signer {
                let wish = signer.wished_view(directory, instance)?.max(view);
                if wish > 0 {
                    state.advertise(directory, signer, wish)?;
                }
            }
            *slot = Some(state);
        }
        Ok(slot.as_mut().expect("initialized ballot"))
    }

    fn advertise(
        &mut self,
        directory: &Path,
        signer: &silt_consensus::Signer,
        view: u64,
    ) -> Result<()> {
        if self
            .own
            .as_ref()
            .is_none_or(|previous| previous.view < view)
        {
            let wish = signer.checkpoint_wish(directory, &self.instance, view)?;
            self.record(signer.account(), wish.view);
            self.own = Some(wish);
            self.last_gossip = None;
        }
        Ok(())
    }

    fn record(&mut self, who: Account, view: u64) {
        let previous = self.seen.entry(who).or_default();
        *previous = (*previous).max(view);
    }

    pub fn receive(&mut self, wish: &Wish, committee: &Committee<'_>) -> Result<()> {
        let who = checkpoint::check_wish(&self.instance, wish, committee)?;
        self.record(who, wish.view);
        Ok(())
    }

    // Strictly over one third includes an honest voter under the same fault
    // assumption as checkpoint finality. More than two thirds can enter. Extra
    // policy minima still apply independently to the actual voting certificate.
    fn thresholds(&self, committee: &Committee<'_>) -> (u64, u64) {
        let mut tally = BTreeMap::<u64, u128>::new();
        let mut total = 0;
        for (account, weight) in committee.members {
            let weight = u128::from(*weight);
            total += weight;
            if let Some(view) = self.seen.get(account) {
                *tally.entry(*view).or_default() += weight;
            }
        }
        let (mut relay, mut enter, mut sum) = (0, 0, 0);
        for (view, weight) in tally.into_iter().rev() {
            sum += weight;
            if relay == 0 && sum * 3 > total {
                relay = view;
            }
            if sum * 3 > 2 * total {
                enter = view;
                break;
            }
        }
        (relay, enter)
    }

    pub fn tick(
        &mut self,
        directory: &Path,
        signer: &silt_consensus::Signer,
        committee: &Committee<'_>,
    ) -> Result<()> {
        loop {
            let (relay, enter) = self.thresholds(committee);
            if relay == enter && enter > self.view {
                self.timeout = if self.view == 0 {
                    Duration::from_secs(VIEW_SECONDS)
                } else {
                    self.timeout
                        .saturating_add(Duration::from_secs(VIEW_SECONDS))
                };
                self.view = enter;
                self.entered = Instant::now();
            }
            let mut wished = relay;
            if self.entered.elapsed() >= self.timeout {
                wished = wished.max(if self.view == 0 {
                    FIRST_LOGICAL_VIEW
                } else {
                    self.view
                        .checked_add(1)
                        .ok_or("checkpoint logical views exhausted")?
                });
            }
            if wished <= self.own.as_ref().map(|w| w.view).unwrap_or(0) {
                return Ok(());
            }
            self.advertise(directory, signer, wished)?;
            // Our relay may be the vote that crosses the second threshold.
        }
    }

    pub fn send_to(&mut self, peers: &[http::Peer]) -> Vec<http::Peer> {
        if self.own.is_none()
            || self
                .last_gossip
                .is_some_and(|sent| sent.elapsed() < GOSSIP_INTERVAL)
        {
            return Vec::new();
        }
        self.last_gossip = Some(Instant::now());
        peers
            .iter()
            .copied()
            .filter(|p| self.pending.insert(*p))
            .collect()
    }
}

pub fn exchange(shared: &Shared, instance: &Instance, wish: Option<Wish>, ports: Vec<http::Peer>) {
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
                    decode::<Wish>(&v).map(Some)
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

#[cfg(test)]
mod tests {
    use super::*;
    use silt_consensus::Signer;

    #[test]
    fn quorum_wishes_rotate_a_stalled_leader_and_recover_the_exact_ballot_after_restart() {
        let directory = std::env::temp_dir().join(format!(
            "silt-wishes-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let inst = Instance {
            genesis: [3; 32],
            anchor: [4; 32],
            height: 24,
        };
        let keys = [1, 2, 3, 4].map(|i| Signer::from_seed(&[i; 32]));
        let members = keys.each_ref().map(|s| (s.account(), 1));
        let committee = Committee {
            members: &members,
            min_signers: 3,
            min_stake: 0,
        };
        let base = FIRST_LOGICAL_VIEW;
        let mut state = None;
        let clock = BallotClock::current(&mut state, &inst, 0, Some(&keys[0]), &directory).unwrap();
        let wish = |id: usize, v| keys[id].checkpoint_wish(&directory, &inst, v).unwrap();
        let high = wish(3, base + 100);
        clock.receive(&high, &committee).unwrap();
        clock.receive(&high, &committee).unwrap();
        clock.tick(&directory, &keys[0], &committee).unwrap();
        assert!(clock.own.is_none());
        assert_eq!(clock.view, 0);
        let mut forged = high.clone();
        forged.view += 1;
        assert!(clock.receive(&forged, &committee).is_err());
        assert!(checkpoint::check_wish(
            &Instance {
                height: 25,
                ..inst.clone()
            },
            &high,
            &committee
        )
        .is_err());
        assert!(checkpoint::check_wish(
            &Instance {
                anchor: [9; 32],
                ..inst.clone()
            },
            &high,
            &committee
        )
        .is_err());
        clock.entered = Instant::now() - INITIAL_WINDOW;
        clock.tick(&directory, &keys[0], &committee).unwrap();
        assert_eq!(clock.own.as_ref().unwrap().view, base);
        assert_eq!(clock.view, 0);
        clock.receive(&wish(1, base), &committee).unwrap();
        clock.tick(&directory, &keys[0], &committee).unwrap();
        assert_eq!(clock.view, base);
        // The higher wish has only 1/4 backing. A silent leader times out
        // locally but each participating key can request only its next view.
        clock.entered = Instant::now() - Duration::from_secs(VIEW_SECONDS);
        clock.tick(&directory, &keys[0], &committee).unwrap();
        assert_eq!(clock.own.as_ref().unwrap().view, base + 1);
        assert_eq!(clock.view, base);
        clock.receive(&wish(1, base + 1), &committee).unwrap();
        clock.tick(&directory, &keys[0], &committee).unwrap();
        assert_eq!(clock.view, base + 1);
        // WAL-backed promises and separately stored wishes keep their own
        // meanings. Reopening a ballot cannot downgrade the vote lock.
        keys[0].bootstrap_promise(&directory, &inst, base).unwrap();
        let mut restarted = None;
        let recovered =
            BallotClock::current(&mut restarted, &inst, base, Some(&keys[0]), &directory).unwrap();
        assert_eq!(recovered.view, base);
        assert_eq!(recovered.own.as_ref().unwrap().view, base + 1);
        assert_eq!(wish(0, base).view, base + 1);
        assert!(keys[0].bootstrap_promise(&directory, &inst, 1).is_err());
        let next = Instance { height: 26, ..inst };
        assert_eq!(keys[0].wished_view(&directory, &next).unwrap(), 0);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn relay_and_entry_use_strict_backing_thresholds() {
        let instance = Instance {
            genesis: [1; 32],
            anchor: [2; 32],
            height: 3,
        };
        let mut slot = None;
        let state =
            BallotClock::current(&mut slot, &instance, 0, None, Path::new("unused")).unwrap();
        let members = [([1; 32], 30), ([2; 32], 30), ([3; 32], 29), ([4; 32], 1)];
        let committee = Committee {
            members: &members,
            min_signers: 3,
            min_stake: 60,
        };
        let base = FIRST_LOGICAL_VIEW;
        state.record([1; 32], base + 5);
        assert_eq!(state.thresholds(&committee), (0, 0));
        state.record([2; 32], base);
        assert_eq!(state.thresholds(&committee), (base, 0));
        state.record([4; 32], base + 1);
        assert_eq!(state.thresholds(&committee), (base + 1, base));
        state.record([3; 32], base + 1);
        assert_eq!(state.thresholds(&committee), (base + 1, base));
        state.record([2; 32], base + 1);
        assert_eq!(state.thresholds(&committee), (base + 1, base + 1));
    }
}
