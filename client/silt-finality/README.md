# Silt finality (`sc-silt-finality`)

Silt finality makes blocks final. A committee of 16 to 150 seats, drawn from the eligible
seats each epoch, votes in rounds. A block is final once a supermajority (`k − ⌊(k−1)/3⌋` of `k`
members) has precommitted to it. The voting rules are GRANDPA's: this crate runs the unchanged
`finality-grandpa` voter (Parity, Apache-2.0), and its gossip, committee changes and
justifications follow `sc-consensus-grandpa`'s design. The changes are ML-DSA-65 votes and
committees drawn from Silt seats. The vote journal comes from Silt's own
`consensus/src/checkpoint/journal.rs`.

This page says what the node does and why. The on-chain rules (seats, committee draw,
inactivity, slashing, rewards) are in `pallets/seats/README.md`.

## Rounds

- **Fixed pace (`RoundPeriodMs`, 30 s on mainnet timing).** A round starts every period: the
  prevote is at the start, the precommit half a period later. Why: votes are large (about
  3.4 KB with ML-DSA-65), so the pace caps gossip at about 2.9 GB a day per committee node at
  150 seats. A faster pace gives quicker finality and costs more bandwidth.
- **Vote one block behind the best (`VOTE_DEPTH = 1`).** Why: the newest block may not have
  reached every member yet. A vote for a block that peers already have counts at once.
- **Votes stop at a pending committee change.** Why: the next committee takes over at that
  block, so the current committee must finalize it first. Each fork carries its own pending
  change in runtime state, so no fork tree is needed.

## Never signing two different votes

- **The vote journal.** Every vote is written to disk and synced *before* it is signed. After a
  crash, the node will not sign a different vote in the same round. Why: two votes in one
  round are an equivocation, and the seat loses its 10 SILT bond.
- **Re-sending, not skipping.** If the voter wants to vote again in a round where the journal
  already holds a vote, the node sends the journaled vote again, as `sc-consensus-grandpa`
  does. Signing is deterministic, so this is the same signed message, never an equivocation.
  Why: peers that restarted too have forgotten it, and without it the round can stay short of
  the threshold.
- **The last completed round is stored** (`completed-<set>.bin`, next to the journal). A
  restarted node resumes after that round and can send its votes to peers that need to catch
  up. Why: members can be one round apart. A node that came back in the next round left the
  others short of the threshold in theirs for good. A local test network stalled this way
  until the round was stored.

## The doppelganger check

Run each seat key on one node only. If two nodes sign for the same seat, their two different
blocks or votes are an equivocation, and the seat is slashed. Before signing anything, a node
therefore:

- **listens for 2 slots and 2 rounds.** Any seal or vote for one of its seats that it did not
  make means another node is running the key. For as long as it runs, the node then never
  signs for that seat, and it logs `🛑 Doppelganger`. Why: this catches a second live node before it can
  cause a slash.
- **leaves each seat's first led slot empty.** Why: the listen window can pass without the seat
  leading any slot. If another node runs the key, it fills the empty slot, and this node sees
  that seal before its own next slot. It costs one empty slot per seat per restart.
- **listens again after catching up.** Why: while syncing, a node hears only old votes, so a
  window spent syncing proves nothing.
- **adopts its own old votes.** A vote from one of its seats, for a round that was already
  under way when the node started, may be its own vote from before a restart. It is recorded
  in the journal, not treated as a doppelganger. In any later round, only another live node
  could have made it.

`--silt-unsafe-skip-doppelganger` turns all of this off. It exists for tests only.

## Gossip

- **Votes and commits are resent to peers that already have them only every 60 s.** New peers
  get every live message at once. Why: the gossip engine asks every 750 ms. Allowing every
  resend made each node upload all live votes about 80 times a minute (1.5–2.3 MiB/s on a
  six-node test network, against about 5 KiB/s now). The occasional resend still repairs
  messages lost in a network split.
- **Commits (finality certificates) go out every 10th round and at committee changes, and only
  3 members send each one** (chosen by round number, spread over the committee). Why: a
  certificate at 150 seats is about 340 KB. If every member sent it, every node would receive
  about 50 MB each time.
- **Only the newest commit stays live.** Older ones, and in the current set any below the
  height this node has finalized, are dropped. Why: live messages are resent each minute. When
  a whole epoch of commits stayed live, commit traffic grew all epoch, to gigabytes a day on
  the 24-hour test run.
- **A vote for a block the node does not have makes it fetch that fork** (from all peers) and
  wait up to a minute. Why: after a network split, each side voted for blocks on its own fork.
  Dropping those votes left the shared round short of the threshold for good.

## Syncing and observers

- **Voters wait while the node is far behind its peers** (the sync service's major-sync flag).
  Why: votes heard while syncing are for old rounds. A first version compared the best
  block's slot with the clock instead. On a slow chain with many empty slots, that read
  "behind" for ever, so voting never resumed.
- **Committee-change blocks always carry a justification.** If one arrives without it, the
  node asks peers for it (`needs_justification`, as in GRANDPA). Why: a node that is not voting
  could otherwise never learn that the committee changed.
- **Warp sync is not supported yet.** Nodes sync in full.

## Counters

Prometheus: `silt_finality_gossip_bytes_total{direction, kind}` (bytes actually sent or
received: vote, commit, neighbor, catch_up), `silt_finality_rounds_total` and
`silt_finality_finalized_height`. `node-subtensor measure-consensus-bytes --from N --to M`
reports the bytes that seals, finality proofs, check-ins and reports add to stored blocks.
