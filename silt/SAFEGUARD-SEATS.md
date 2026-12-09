# Founder safeguard seats (Lee, Dec 9)

Status: **decided in principle**. The numbers below are the working values; Lee and Claude finalize them before the v2 go/no-go, the same way the 90-day governance window was decided. Once final, fold the rules into DESIGN.md under Consensus.

## The problem

Silt v2 seats are open: anyone can bond 10 SILT per account, and nobody can tell one person with many accounts from many people. The only defence is cost. To finalize anything, an attacker needs more than two-thirds of the committee's votes, so the chain is only as safe as the SILT that honest operators have bonded.

At block 400,001 very little SILT is bonded. If only a few dozen honest founding seats are online, a few hundred attacker seats (a few thousand SILT) could stall finality or finalize a false history (for example a double-spend of their own SILT). Growth limits and probation slow a takeover down, but they don't stop one. Founding seats that bonded but don't actually run a node make it worse, because they count as missing votes.

## The decision

For the first year of Silt v2, two of the founder's seats carry extra **finality** weight. That weight shrinks to normal on a fixed schedule enforced by the runtime.

- **Two safeguard seats.** Two of the founder's seats (within the founder's pledge of at most 3 seats). Each is an ordinary seat: a permanent 10 SILT bond, one account each, its own post-quantum seat key, and its own node on its own host.
- **Extra voting power, no extra money.** Each safeguard seat earns exactly one equal share of each epoch's rewards, like any other seat, and only while active under the normal rules. Its leader chance for block production is the same as any seat's. Only its **finality vote weight** is higher.
- **Weight:** 75 votes per safeguard seat (150 in total), alongside the 150 randomly drawn seats at 1 vote each.
- **Always on the committee.** Safeguard seats sit on every committee and are left out of the random draw, so they are never counted twice. While fewer than 150 other seats are eligible, all of those seats join the committee as usual, plus the safeguard seats.
- **Threshold:** unchanged rule, more than two-thirds of all committee votes. At full weight: 300 votes, 201 needed.
- **Schedule:** full weight (75 each) for the first 5,256,000 blocks (about 6 months at 3 seconds). Then a straight line down to 1 vote each by block 10,512,000 (about 1 year), recalculated each epoch. After that, safeguard seats are ordinary seats with 1 vote and join the random draw like everyone else.
- **Fixed at the switch.** The two safeguard seats are named in the v2 migration. They can't be added to, swapped or given more weight later, except by a runtime upgrade during the steward window.
- **Same punishments.** A safeguard seat that double-signs loses its bond and is removed, like any seat.
- **Separate keys.** Safeguard seat keys are online voting keys, separate from the offline steward (upgrade) keys and from the emergency key.

## Why 75 each (the trade-off with two hosts)

With two hosts, the founder can't have both "full control" and "one host can fail without stopping finality":

- Full control (the two seats finalize alone) needs more than 150 votes per seat. Then either host going down stops finality, so each host becomes a single point of failure.
- At 75 each, the founder can block finality but can't finalize alone, and finality survives one host being down.

75 each is the better trade. During the first 90 days the steward keys can upgrade the runtime anyway, so full control at the start adds nothing that matters.

## What it means over time

| | Months 0–6 (full weight) | Months 6–9 (decaying) | Months 9–12 | After 12 |
| --- | --- | --- | --- | --- |
| Both safeguard seats online | Finalize with 51 of 150 drawn seats | Needs more drawn seats as the weight falls | Mostly the drawn seats | Ordinary rules |
| One safeguard seat down | Finalize with 126 of 150 drawn seats | Gets easier as the weight falls | Little effect | n/a |
| Both down | Finality pauses until one is back, or the emergency redraw after 24 hours | Same | Little effect | n/a |
| Attacker holding every drawn seat | Can't finalize a false block. Stalling needs 100 drawn seats | Can't finalize a false block | Safety rests on the honest seat pool | Ordinary rules |
| Founder alone | Can block finality, can't finalize alone | Blocking power shrinks | Small | None |

Blocks and transactions keep going whenever finality pauses.

## Founder powers, all with end dates

| Power | What it can do | Ends |
| --- | --- | --- |
| Steward keys (2 of 3) | Upgrade the runtime | v2 block 2,592,000 (about 90 days), removed by the runtime itself |
| Safeguard seats | Extra finality weight: full for 6 months, then decaying | About 1 year (10,512,000 blocks) |
| Emergency key | After 24 hours with no finality, redraw the committee from seats that produced blocks in the last 2 hours (offline safeguard seats are left out). Nothing else. | About 1 year, the same height as the safeguard decay (new: previously it had no end) |

In short: **governance is decentralized after about 3 months, and chain security over about 1 year.**

## Why

- **Why the founder?** At the switch, the founder has mined most of the SILT in existence. In any open chain, early security comes from whoever holds the scarce resource. Using it to make a takeover impossible for everyone else is safer than hoping enough independent seats turn up on day one.
- **Why extra weight instead of many seats?** Running hundreds of nodes isn't practical. Weight gives the same protection with two nodes, and it can decay automatically.
- **Why no extra rewards?** The safeguard protects the chain. It must not pay the founder more than any other operator.
- **Why two seats on two hosts?** One host going down shouldn't pause finality, and one stolen key gives a thief half the safeguard weight, not all of it. A third host would add a little more resilience at extra cost; two hosts kept running properly is the operator's job, like any other operator.
- **Why hold for 6 months, then decay?** The first months are when the honest seat pool is smallest. Holding full weight covers that period, and the straight-line decay after it hands security over gradually and visibly. Nobody has to trust the founder to give power back.
- **Why end the emergency key at 1 year?** It exists because a GRANDPA-style committee hands over to the next one through a finalized block. If more than a third of a committee's votes vanish, the handover itself can't be finalized and finality can't restart on its own. In the first year the network is small and that risk is highest. After that, the founder should hold no special power at all.

## Trust assumptions to state in the docs

- For about the first 9 months, the founder can stall finality. The founder can't finalize a block without drawn seats agreeing.
- If both safeguard nodes are offline in the first months, finality pauses until one returns or the emergency redraw runs. Blocks and transactions continue.
- The safeguard seat keys are valuable while their weight is high and must be protected accordingly.

## Docs to update when final

- Consensus page: the safeguard seats, the schedule and the reasons.
- Security model: the new trust assumptions and their end dates.
- Governance page: the "3 months governance, 1 year security" summary and the emergency key's end date.
- Founding seat grants page: two of the founder's 3 seats carry extra finality weight for 1 year and earn a normal share.
- llms.txt: one fact line.

Don't publish operational details (servers, providers, regions, addresses of the safeguard nodes, or where keys are kept).

## Where the two seats run (private; keep out of public docs)

- **Seat 1:** the existing founding-validator server.
- **Seat 2:** the existing cross-region standby server. It stays a key-less standby for the v47 founding validator until Silt v2 is live, because it is still needed if the v47 bridge runs longer. It becomes seat 2 at the switch. Resize it to at least 2 vCPU / 4 GB beforehand (it is the smallest size today). The resize needs Lee's go-ahead.
- **Spare:** Lee's Mac keeps a full copy of the chain. It drops offline now and then, so it isn't a safeguard host.
- **One key, one machine.** Each seat key lives on exactly one server. If a server dies, rebuild it; never start a copy of its key on another machine while the original could still be running, because two signers count as double-signing and burn the bond. One host down doesn't stop finality, so there is no need to rush a failover.
- **Keep both running:** monitoring alerts on either host, a tested rebuild procedure for each, and snapshots after the switch.
- **Rough cost:** about $65 a month for both, against about $53 today (only the standby resize is new).

## Build notes

- GRANDPA supports weighted voters natively, so the committee is the 150 drawn seats at weight 1 plus the 2 safeguard seats at the current weight.
- The weight is a pure function of the v2 block height: 75 until block 5,256,000, then a straight line to 1 at block 10,512,000. Compute it once per epoch, as an integer that rounds down and never goes below 1.
- Add to the required tests: the schedule at its boundaries (start, 6 months, about 9 months, end); one and both safeguard nodes offline; a safeguard seat double-signing; an attacker holding every drawn seat at each stage; emergency redraw with offline safeguard seats, before and after its end height.
