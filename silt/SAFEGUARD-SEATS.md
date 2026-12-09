# Founder safeguard seats (Lee, Dec 9)

Status: **decided in principle**. The numbers below are the working values; Lee and Claude finalize them before the v2 go/no-go, the same way the 90-day governance window was decided. Once final, fold the rules into DESIGN.md under Consensus.

## The problem

Silt v2 seats are open: anyone can bond 10 SILT per account, and nobody can tell one person with many accounts from many people. The only defence is cost. To finalize anything, an attacker needs more than two-thirds of the committee's votes, so the chain is only as safe as the SILT that honest operators have bonded.

At block 400,001 very little SILT is bonded. If only a few dozen honest founding seats are online, a few hundred attacker seats (a few thousand SILT) could stall finality or finalize a false history (for example a double-spend of their own SILT). Growth limits and probation slow a takeover down, but they don't stop one. Founding seats that bonded but don't actually run a node make it worse, because they count as missing votes.

## The decision

For the first year of Silt v2, the founder's three seats carry extra **finality** weight. That weight shrinks to normal on a fixed schedule enforced by the runtime.

- **Three safeguard seats.** These are the founder's three seats, the same "at most 3 seats" the founder already pledged. Each is an ordinary seat: a permanent 10 SILT bond, one account each, its own post-quantum seat key, and its own node.
- **Extra voting power, no extra money.** Each safeguard seat earns exactly one equal share of each epoch's rewards, like any other seat, and only while active under the normal rules. Its leader chance for block production is the same as any seat's. Only its **finality vote weight** is higher.
- **Weight:** 150 votes per safeguard seat at the switch (450 in total), alongside the 150 randomly drawn seats at 1 vote each.
- **Always on the committee.** Safeguard seats sit on every committee and are left out of the random draw, so they are never counted twice. While fewer than 150 other seats are eligible, all of those seats join the committee as usual, plus the safeguard seats.
- **Threshold:** unchanged rule, more than two-thirds of all committee votes. At the switch: 600 votes, 401 needed.
- **Decay:** each safeguard seat's weight falls in a straight line from 150 to 1 over 10,512,000 blocks (about 1 year at 3 seconds), recalculated each epoch. After that, safeguard seats are ordinary seats with 1 vote and join the random draw like everyone else.
- **Fixed at the switch.** The three safeguard seats are named in the v2 migration. They can't be added to, swapped or given more weight later, except by a runtime upgrade during the steward window.
- **Same punishments.** A safeguard seat that double-signs loses its bond and is removed, like any seat.
- **Separate keys.** Safeguard seat keys are online voting keys, separate from the offline steward (upgrade) keys and from the emergency key. Each seat runs on its own server, with no two on the same provider.

## What it means over time

With 450 safeguard votes decaying to 3 over 12 months, and 150 drawn votes:

| Months after the switch | Founder | Attacker holding every drawn seat |
| --- | --- | --- |
| 0 to about 4 | Can finalize alone (full control) | Can't finalize, can't stall |
| about 4 to about 10 | Can block finality, can't finalize without drawn seats | Can't finalize a false block |
| about 10 to 12 | Small weight | Safety now rests on the honest seat pool |
| after 12 | Ordinary seats | Ordinary rules |

## Founder powers, all with end dates

| Power | What it can do | Ends |
| --- | --- | --- |
| Steward keys (2 of 3) | Upgrade the runtime | v2 block 2,592,000 (about 90 days), removed by the runtime itself |
| Safeguard seats | Extra finality weight, decaying | About 1 year (10,512,000 blocks) |
| Emergency key | After 24 hours with no finality, redraw the committee from seats that produced blocks in the last 2 hours. Nothing else. | About 1 year, the same height as the safeguard decay (new: previously it had no end) |

In short: **governance is decentralized after about 3 months, and chain security over about 1 year.**

## Why

- **Why the founder?** At the switch, the founder has mined most of the SILT in existence. In any open chain, early security comes from whoever holds the scarce resource. Using it to make a takeover impossible for everyone else is safer than hoping enough independent seats turn up on day one.
- **Why extra weight instead of many seats?** Running hundreds of nodes isn't practical. Weight gives the same protection with three nodes, and it can decay automatically.
- **Why no extra rewards?** The safeguard protects the chain. It must not pay the founder more than any other operator.
- **Why three seats instead of one?** One node going down shouldn't pause finality. At the switch, two of the three safeguard seats plus 101 drawn seats can finalize. One stolen key gives a thief a third of the safeguard weight, not all of it.
- **Why decay instead of a cliff?** A sudden switch-off would expose the chain all at once. A straight line hands security over gradually and visibly, and nobody has to trust the founder to give power back.
- **Why end the emergency key at 1 year?** It exists because a GRANDPA-style committee hands over to the next one through a finalized block. If more than a third of a committee vanishes, the handover itself can't be finalized and finality can't restart on its own. In the first year the network is small and that risk is highest. After that, the founder should hold no special power at all.

## Trust assumptions to state in the docs

- For about the first 4 months, the founder can finalize any valid history, including reversing their own recent transactions. Until about month 10, the founder can stall finality.
- If two of the three safeguard nodes are offline early on, finality pauses. Blocks and transactions continue.
- The safeguard seat keys are valuable while their weight is high and must be protected accordingly.

## Docs to update when final

- Consensus page: the safeguard seats, the decay table and the reasons.
- Security model: the new trust assumptions and their end dates.
- Governance page: the "3 months governance, 1 year security" summary and the emergency key's end date.
- Founding seat grants page: the founder's 3 seats carry extra finality weight for 1 year and earn a normal share.
- llms.txt: one fact line.

Don't publish operational details (servers, providers, regions, addresses of the safeguard nodes, or where keys are kept).

## Where the three seats run (private; keep out of public docs)

- **Seat 1:** the existing founding-validator server.
- **Seat 2:** the existing cross-region standby server. It stays a key-less standby for the v47 founding validator until Silt v2 is live, because it is still needed if the v47 bridge runs longer. It becomes seat 2 at the switch. Resize it to at least 2 vCPU / 4 GB beforehand (it is the smallest size today). The resize needs Lee's go-ahead.
- **Seat 3:** a new server at a second cloud provider, in a third location, so one provider's outage can't take out two seats. At least 2 vCPU / 4 GB, Debian 13. Check the provider's terms allow blockchain nodes before signing up.
- **Spare:** Lee's Mac keeps a full copy of the chain. It drops offline now and then, so it isn't one of the three.
- **One key, one machine.** Each seat key lives on exactly one server. If a server dies, rebuild it; never start a copy of its key on another machine while the original could still be running, because two signers count as double-signing and burn the bond. With three seats, losing one doesn't stop finality, so there is no need to rush a failover.
- **Rough cost:** about $70–90 a month for all three, against about $53 today.

## Build notes

- GRANDPA supports weighted voters natively, so the committee is the 150 drawn seats at weight 1 plus the 3 safeguard seats at the current weight.
- The weight is a pure function of the v2 block height. Compute it once per epoch, as an integer that rounds down and never goes below 1.
- Add to the required tests: the decay at its boundaries (start, 4 months, 10 months, end); one and two safeguard nodes offline; a safeguard seat double-signing; an attacker holding every drawn seat at each stage; emergency redraw before and after its end height.
