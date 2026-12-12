# Mainnet v47 plan

v47 closes the remaining risks between now and Silt v2. Mining still ends at
block 400,000 and validator finality starts at 400,001. The goal is the v2
switch at 400,001. If v2 isn't ready by then, v47 keeps the chain safe and
supply flat until v2 ships.

Times assume the measured mainnet pace of 3.2 seconds per block (Dec 8, 2026, tip 105,492):

| Block | What happens | Expected (UTC) |
|---|---|---|
| 300,000 | The bridge installs the v47 runtime (spec 47). Nodes on v46 or older stop following. | Dec 15, ~22:00 |
| 400,000 | Last mined block. Total supply is now 100,000 SILT. | Dec 19, ~12:00 (about 6 am Chicago, give or take a few hours; set by the block, not the clock) |
| 400,001 | First validator-finalized block (founder only until v2). | Dec 19 |

## 1. Does this need a runtime upgrade, a node release, or both?

**Both, shipped together as one release, activating at block 300,000.**

| Change | Where | Why |
|---|---|---|
| No block subsidy after 400,000 | Runtime (spec 47) | Minting is a state-transition rule; only the runtime can change it. |
| Refuse reorgs deeper than 100 blocks | Node | Fork choice lives in the node. No runtime change. |
| New checkpoint at 100,000 (one more at build time) | Node | Same as v46's checkpoints. |
| `silt-sdk-node revert` | Node | Recovery tool for a node stuck on a minority branch. |

On this chain a runtime reaches mainnet only through the node: each release
carries a "bridge" runtime that the node substitutes at a fixed height. The
bridge checks the chain and installs the successor. (The steward upgrade path
exists, but it needs signatures and isn't the rehearsed route.) So any runtime
change needs a node release.

### Why replace v46 at block 300,000 instead of adding a second switch

v47 uses the same mechanism and height as v46. Its bridge installs spec 47
instead of spec 46. The alternative, keeping v46's switch at 300,000 and adding
a 46→47 switch at roughly 350,000, was rejected because:

- it would need a new kind of bridge (runtime 46 replacing itself), which has never been rehearsed;
- it would mean two chain splits instead of one, and a shorter install window before 400,000;
- v46 has had essentially no outside uptake: one download of `operator.tar.gz` as of Dec 8.

### Can v46 nodes stay on the chain? Could the change come on-chain instead?

Lee asked whether v47 could keep v46's block-300,000 switch and deliver the
zero subsidy later as an on-chain upgrade, with the reorg limit and checkpoints
as a node-only change that works alongside v46. The facts, from the v46 code:

1. **A v46 node at block 300,000 leaves the chain.** The v46 and v47 bridges
   install different runtimes, so their state after block 300,000 differs. Each
   side rejects the other's blocks, and v46 miners would keep extending a separate chain.
2. **Runtime 46 can't take an on-chain upgrade during mining.** An upgrade is
   accepted only after the last mined block (`TerminalPow` must exist), in a
   dedicated validator-stage block. It also needs two of the three steward
   approvals and a notice of at least 57,600 blocks (about two days). So
   the earliest an on-chain zero-subsidy upgrade could take effect is a few blocks
   after 400,001. The founder would be paid subsidy until then, and enacting an
   upgrade inside an SCP block has never been rehearsed.
3. **v46 nodes can't follow a spec 47 chain anyway.** Their SCP import recognizes
   only spec 46. After any runtime upgrade they stop at the first block that runs
   the new runtime, so every node needs a new release at some point either way.
4. The reorg limit and checkpoints *are* node-only. A v46-compatible node with
   just those would work, but it would not stop the subsidy.

**Recommendation: one switch, at block 300,000, with v47 required before then.**
It is the only option where the full path (bridge, mining, handoff, zero subsidy)
has been rehearsed end to end. It mints nothing after 400,000, and it needs no
steward signatures or notice period. The on-chain route would still require
every node to upgrade (before 400,000), would pay some subsidy, and would hinge
on an unrehearsed upgrade inside an SCP block. Its only advantage is a softer
failure: a forgotten v46 node would halt instead of splitting. With
essentially no outside v46 installs, that doesn't outweigh the risks.

Consequence: **everyone must upgrade: v47 is required before block 300,000,**
and v46 must not be used. A v46
node would install spec 46 at 300,000 and follow a different chain from then on.
That includes Lee's miner and the droplet, which run v46 today.

## 2. What operators must install

| Who | What | Deadline |
|---|---|---|
| Every miner | v47 node release (same `--mine-to`) | before block 300,000 (~Dec 15 22:00 UTC) |
| Every node/observer | v47 node release on the existing database | before block 300,000 |
| Founding validator (droplet) | v47, plus the failover setup in section 5 | v47 before 300,000; failover before 400,000 |
| Wallet users | Nothing | n/a |

Nothing more needs installing between 300,000 and 400,000. The v47 runtime
already carries the zero-subsidy rule, and the node already carries the reorg
limit.

Install is the same as v46: stop cleanly, keep the database, start the new
release on it. The release should be out by **Dec 11** so operators have four
days.

## 3. Deep-reorg protection (node)

`substrate/sdk-node/src/checkpoints.rs`, enforced in `ImportVerifier::verify`:

- A node refuses any new block whose branch forks more than **100 blocks** below
  the node's own best block. In other words, the canonical block at
  `best − 100` must be an ancestor of the new block. Otherwise the import fails
  with `refusing a reorg deeper than 100 blocks`.
- Checkpoints pin old history: 61,233, 80,000 and 82,000, plus 100,000 and 105,000
  in v47. On Dec 8 the two new hashes matched on three separate nodes: the
  founding miner, the local Mac observer, and the droplet archive. The droplet
  was read through the public RPC at `rpc.siltnetwork.org`, whose peer ID differs
  from both Mac nodes.

**Trade-off Lee should know about.** 100 blocks is only about **5 minutes** at
3.2 s per block. If a miner is cut off for more than 5 minutes but keeps mining,
it and the rest of the network will each refuse the other's branch. That is a
chain split, and it needs a manual fix. The most likely case is the Mac miner
losing its tunnel while it keeps mining. Mitigations:

1. Recovery is simple. On the stuck node: stop it, run
   `silt-sdk-node revert --chain <spec> --base-path <base> <N>` with N greater than
   the depth of its own branch, then start it again. It resyncs the majority chain.
2. The rehearsal confirmed that **a node keeps mining with zero peers.** So
   watch the miner's peer count and pause mining if it stays at zero for more
   than a minute. A short follow-up change could make the node stop mining by
   itself when it has no peers.
3. If that risk feels too high, raise `MAX_REORG_DEPTH` (it's one constant). 300
   blocks is about 16 minutes. The limit only bounds how deep an attacker can
   rewrite; the checkpoints still protect everything older.

After block 400,000 the limit no longer matters: SCP finality already makes
finalized blocks irreversible.

## 4. No block subsidy after 400,000 (runtime spec 47)

- New feature `no-bridge-subsidy`, enabled by `mainnet-scp-v47`. `block_subsidy(h)`
  is 0 for `h > 400,000`. The supply audit uses `supply_through(h)`, which stops at
  `issued_through(400,000)` = **100,000 SILT exactly**.
- Transaction fees are still paid to the voters (the founder) through the
  existing reward path. Zero amounts were checked through the delayed escrow and
  reward-buy code.
- Subnet **alpha** emissions are a separate per-subnet schedule and are unchanged.
- Mining (≤ 400,000) is unchanged: `settle_pow` still pays `subsidy(h)`.
- Note for v2: v2 should start its SILT emission at its own activation height
  and must not back-pay the gap.

## 5. The droplet as a single point of failure

**Current setup** (DigitalOcean, read-only check on Dec 8):
`silt-observer` in sfo3, 1 vCPU / 2 GB / 50 GB, weekly backups on, one backup so
far. It runs the observer and the founding validator. `silt-relay-admin` is in
sfo2 (same metro). From block 400,001 the founder is the only voter (threshold 1).

**What failure looks like.** If the validator stops, the chain **stops** making
blocks. There's no fork and no loss. It resumes from the same height when the
validator returns. With v47 no SILT is minted while it's stalled, so there's no
economic damage, only downtime. The real danger is a bad recovery, not the outage
itself:

> **Never let two copies of the founder key sign at the same time.** With one
> voter, two signers can finalize two different blocks at the same height. That is
> an unrecoverable split. The node already refuses to sign if its vote journal and
> database disagree. But a standby with a **fresh** database has no journal marker
> and would happily sign. Failover must therefore move the database and the
> journal **together**, and the old machine must be fenced (powered off) first.

**Do before block 400,000** (each needs Lee's go-ahead, since they touch the droplet):

1. **Resize** `silt-observer` to at least 2 vCPU / 4 GB. One vCPU running the
   observer, the validator and the TLS gateway together, with 2 GB of RAM, is the
   most likely cause of an outage (OOM, CPU starvation).
2. **Put the node base path and signing journal on a DigitalOcean Block Storage
   volume** (in sfo3). If the droplet dies, the volume can be detached and attached
   to a replacement droplet with the exact database and journal pair. This makes
   compute replaceable within the region.
3. **Take an on-demand snapshot** after v47 is installed and synced, and again
   just after 400,001.
4. **Cold standby in another region** (for example nyc3): a v47 observer synced
   from peers, with **no founder key on it**. It keeps an up-to-date chain copy for
   a region-level outage and serves peers if the droplet goes down.
5. **Monitoring.** Alert Lee if the finalized height stops advancing for 2
   minutes, or if the droplet's validator service restarts. A cron job on the Mac
   reading the public RPC is enough.
6. Keep the Mac observer and miner on v47 as a third copy of history.

**Status (Dec 8, 2026).**

| Item | State |
|---|---|
| Resize | Done: `s5-2vcpu-4gb-50gb` (2 vCPU / 4 GB, $40.67/month). Snapshot `silt-observer-v47-pre-resize-20261208` taken first. |
| Volume | Done: `silt-observer-data` (20 GB, sfo3, ext4, mounted at `/mnt/silt-data`). `/srv/silt/archive`, `/srv/silt/scp-observer-state` and `/var/lib/private/silt-founding-validator` are bind-mounted from it at their old paths. The empty mountpoints underneath are immutable (`chattr +i`), so nothing can start fresh on the root disk if the volume is missing. The validator unit has `RequiresMountsFor` on all three. A test reboot brought everything back. The originals are kept on the root disk as `*.pre-volume`. |
| Snapshot | Pre-resize snapshot done. Take another just after 400,001. |
| Standby | Done: `silt-standby-nyc1` (nyc1, Debian 13, 1 vCPU / 2 GB, `137.184.155.68`), set up by `standby-setup.py`. It runs a v47 archive observer as systemd unit `silt-standby-observer`, synced from peers, with checkpoints 61,233 and 105,000 verified. It has **no founder key and no validator service**. The firewall (ufw) allows only SSH and p2p (30333), and RPC is on localhost only. A 2 GB droplet needs swap and `--trie-cache-size=134217728`: without them the sync stalled out of memory near block 59,000. |
| Monitoring | Done: a launchd job on the Mac (`org.project-silt.watch`) reads the miner's RPC every minute. It sends a notification if the best block stalls for 3 minutes, if the miner has zero peers, or, after 400,000, if finality stalls for 2 minutes. |
| Mac observer | Done: on v47, so the miner, the Mac observer and the droplet are all on v47. |

**The founder keys are not on the volume.** `/etc/silt-founding-validator/voting.key` and
`unlock.cred` live on the droplet's root disk. The droplet has no TPM, so `unlock.cred` is
encrypted with that machine's systemd host key (`/var/lib/systemd/credential.secret`) and
**cannot be decrypted on any other machine**. Moving the volume to a replacement droplet
therefore also means restoring `voting.key` (from Lee's offline copy or a snapshot) and
re-creating `unlock.cred` on the new host with `systemd-creds encrypt`. Lee types the
passphrase. Budget for this in the failover time.

**Failover runbook** (Lee runs the key steps):

1. Confirm the validator is really down: finalized height stalled, and the droplet unreachable or the service failing.
2. **Fence the primary first:** power it off from the DigitalOcean console, and
   disable its validator service before it is ever powered on again.
3. Same region: detach the volume, attach it to a new droplet built from the v47
   install (or from the latest snapshot), mount it at the same paths, restore
   `voting.key`, re-create `unlock.cred` on the new host, and start the validator
   on that database and journal pair. Lee types the key passphrase.
4. Region lost (volume unavailable): wait if the outage is expected to be short;
   the chain is safe while stalled. Only if it will be long, start the founder
   on the cross-region standby **after** confirming the old region's droplet is
   powered off. Accept that votes from the last seconds before the outage may
   not have propagated. Then check finality on two independent observers before
   announcing.
5. Check that finality has resumed on the Mac observer and the standby.

The real fix is v2's committee finality: more than one validator, with keys on
separate machines.

## 6. Rehearsal

`.runs/v47/` (local, not committed) reuses v46's private rehearsal. It starts
from a seeded copy of mainnet history with disposable keys, and nothing touches
the live chain. It checks:

1. The bridge at 300,000 installs spec 47.
2. A reorg shallower than 100 blocks is accepted, and a deeper one is refused.
3. After 400,000: `PowIssued + PosIssued` stays at 100,000 SILT and the founder
   gets fees only.
4. Second validator bonded and refused (same as v46).
5. Validator stopped and restarted: finality resumes from the same height.

Results: see "Rehearsal results" below.

## 7. What Lee needs to do

1. Approve and run the release signing (ML-DSA release key), then approve publishing.
2. Approve installing v47 on the miner and the droplet before block 300,000.
3. Approve the droplet changes in section 5 before block 400,000.
4. After publishing, the README upgrade notice changes from v46 to v47, and the
   v46 release gets marked as superseded.

## Rehearsal results

Run on Dec 8, 2026 with `.runs/v47/rehearse.sh`. It starts from a seeded copy of
mainnet history, uses disposable keys, and runs on an isolated Docker network.
The release node and runtimes came from this branch:
`successor.wasm` 5ddf05c9…ba58d, production `bridge.wasm` 8bec832d…d68f.

| Check | Result |
|---|---|
| Bridge at block 300,000 installs `silt-pq` 47 | Passed |
| Two isolated miners fork at 300,301. A is 40 blocks deep, B is heavier | A switched to B: **accepted** |
| Same, with A 120 blocks deep (A at 300,421, B at 300,501) | A stayed on its own branch and logged `refusing a reorg deeper than 100 blocks`: **refused** |
| Handoff: 400,000 mined, 400,001 finalized, finality past 400,012 | Passed |
| Second validator bonded and refused (closed roster) | Passed |
| `PowIssued + PosIssued` at 400,000 and at finalized 400,018 | 100,000 SILT both times; `PosIssued` = 0 |
| Founder validator stopped for 30 s and restarted | Chain waited at 400,012, then resumed (400,017) |

Two lab-only adjustments were needed: the reorg forks start at 300,301,
because the seeded archive has no blocks below 299,999 for sync's ancestor
search, and the reorg check skips heights at or below the finalized block.
Neither affects mainnet: every block is present there, and nothing is
finalized before 400,001.
