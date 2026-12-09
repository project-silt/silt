# Founder safeguard seat (Lee, Dec 9)

Status: **decided in principle**. The numbers below are the working values; Lee and Claude finalize them before the v2 go/no-go, the same way the 90-day governance window was decided. Once final, fold the rules into DESIGN.md under Consensus.

## The problem

Silt v2 seats are open: anyone can bond 10 SILT per account, and nobody can tell one person with many accounts from many people. The only defence is cost. To finalize anything, an attacker needs more than two-thirds of the committee's votes, so the chain is only as safe as the SILT that honest operators have bonded.

At block 400,001 very little SILT is bonded. If only a few dozen honest founding seats are online, a few hundred attacker seats (a few thousand SILT) could stall finality or finalize a false history (for example a double-spend of their own SILT). Growth limits and probation slow a takeover down, but they don't stop one. Founding seats that bonded but don't actually run a node make it worse, because they count as missing votes.

An on-chain rule alone can't add honest votes: finality votes must be signed live by a running node. So the safeguard is one founder seat, on the founder's regular node, with enough vote weight to control finality for the first year.

## The decision

- **One safeguard seat.** One of the founder's seats (within the founder's pledge of at most 3 seats). It is an ordinary seat: a permanent 10 SILT bond, one account, one post-quantum seat key, running on the founder's regular node.
- **Extra voting power, no extra money.** It earns exactly one equal share of each epoch's rewards, like any other seat, and only while active under the normal rules. Its leader chance for block production is the same as any seat's. Only its **finality vote weight** is higher.
- **Weight:** 450 votes, alongside the 150 randomly drawn seats at 1 vote each. That is more than two-thirds of the total, so the founder seat alone can finalize (full control).
- **Always on the committee.** The safeguard seat sits on every committee and is left out of the random draw, so it is never counted twice. While fewer than 150 other seats are eligible, all of those seats join the committee as usual, plus the safeguard seat.
- **Threshold:** unchanged rule, more than two-thirds of all committee votes. With full weight: 600 votes, 401 needed.
- **Schedule:** full weight for 10,512,000 blocks (about 1 year at 3 seconds). At that block it drops to 1 vote and becomes an ordinary seat that joins the random draw like everyone else. No action from anyone is needed.
- **Fixed at the switch.** The safeguard seat is named in the v2 migration. It can't be swapped or given more weight later, except by a runtime upgrade during the steward window.
- **Same punishments.** If the safeguard seat double-signs, it loses its bond and is removed, like any seat (and the safeguard ends).
- **Separate key.** The safeguard seat key is an online voting key, separate from the offline steward (upgrade) keys and from the emergency key.
- **Revoke and replace (2 of 3).** For the same first year, the three offline steward keys, any 2 of 3 together, can do one thing: switch off the safeguard seat's voting key or replace it with a new one. Nothing else: they can't change its weight, move its bond, change any other seat or setting, or extend the end height. This power is separate from the steward upgrade power, which still ends at about 90 days. It ends at the same height as the safeguard seat.

## What it means during the first year

| Situation | Result |
| --- | --- |
| Founder node online | Finalizes on its own (450 of 401 needed); drawn seats vote alongside |
| Founder node down | Finality pauses until it's back. Blocks and transactions continue |
| Attacker holding every drawn seat | Can't finalize and can't stall (150 votes; the founder alone is enough) |
| Founder alone | Full control: can finalize any valid history, or stall |

After 1 year: ordinary rules. The honest seat pool must be large enough by then to stand on its own; track it during the year.

Weight is a dial. With one key, the founder node being down pauses finality at any weight from 75 up, so a higher weight costs no extra availability. 150 would have been a veto only (block, not finalize alone). Lee chose full control for the first year (Dec 9): anything above 300 gives it, and 450 is used for a clear margin. Block validity is unchanged: every node still rejects invalid blocks, so full control can't forge signatures, move other people's funds or break the supply rules. It decides which valid history is final.

## Founder powers, all with end dates

| Power | What it can do | Ends |
| --- | --- | --- |
| Steward keys (2 of 3) | Upgrade the runtime | v2 block 2,592,000 (about 90 days), removed by the runtime itself |
| Safeguard seat | 450 finality votes: full control of finality for the whole period | About 1 year (10,512,000 blocks) |
| Revoke and replace (steward keys, 2 of 3) | Switch off the safeguard voting key or replace it. Nothing else. | About 1 year, the same height as the safeguard seat |
| Emergency key | After 24 hours with no finality, redraw the committee from seats that produced blocks in the last 2 hours. Nothing else. | About 1 year, the same height as the safeguard seat (new: previously it had no end) |

In short: **governance is decentralized after about 3 months, and chain security after about 1 year.**

## Why

- **Why the founder?** At the switch, the founder has mined most of the SILT in existence. In any open chain, early security comes from whoever holds the scarce resource. Using it to make a takeover impossible for everyone else is safer than hoping enough independent seats turn up on day one.
- **Why extra weight instead of many seats?** Running hundreds of nodes isn't practical. Weight gives the same protection with one node, and it ends automatically.
- **Why not a key that stays offline?** The dangerous attack (finalizing a false history) takes minutes, and finality can't be undone. Only a live vote can stop it. An offline key could only react after the damage.
- **Why no extra rewards?** The safeguard protects the chain. It must not pay the founder more than any other operator.
- **Why full control?** With one key, a veto and full control have the same downside (finality pauses if the node is down). Full control also means no attacker can even stall finality during the first year.
- **Why a 2-of-3 revoke instead of a 2-of-3 vote?** A vote is signed every few seconds, so a 2-of-3 vote would need three always-online machines and custom vote-counting code in finality. The revoke is used only in an emergency, so its keys can stay offline. It means a stolen or compromised voting key can be shut out without a runtime upgrade, including after the steward upgrade power ends, and a thief would need 2 of the 3 offline keys to take the safeguard over for good.
- **Why one key on one machine, not the same key on several?** Two machines signing with one key will sooner or later sign two different votes in the same round (for example during a network split, each thinking the other is down). That is double-signing: the seat is removed and its weight is counted on both sides of a conflict. A node being down only pauses finality, which is safe; double-signing is not.
- **Why a fixed end at 1 year?** The honest seat pool needs time to grow. The end height is written into the runtime, so nobody has to trust the founder to give power back.
- **Why end the emergency key at 1 year?** It exists because a GRANDPA-style committee hands over to the next one through a finalized block. If more than a third of a committee's votes vanish, the handover itself can't be finalized and finality can't restart on its own. In the first year the network is small and that risk is highest. After that, the founder should hold no special power at all.

## Trust assumptions to state in the docs

- For the first year, the founder controls finality: the founder seat alone can finalize any valid history (including reversing the founder's own recent, unfinalized transactions) or stall finality. It can't make invalid blocks valid: no forged signatures, no moving other people's funds, no extra SILT.
- If the founder's node is offline during the first year, finality pauses until it returns. Blocks and transactions continue.
- The safeguard seat key gives full control of finality while its weight is high. Whoever steals it has that control until the end height or until the 2-of-3 revoke shuts it out. A thief who uses the key at once could try to keep the revoke from taking effect, so the revoke protects best against a theft that is spotted quickly. The key's own protection still matters most.

## Public docs (published Dec 9, silt PR #34, Pages PR #14)

- Consensus page: the safeguard seat, the 1-year end and the reasons.
- Security model: the new trust assumptions and their end dates.
- Governance page: the "3 months governance, 1 year security" summary, the 2-of-3 revoke power and the end dates of both it and the emergency key.
- Founding seat grants page: one of the founder's 3 seats carries extra finality weight for 1 year and earns a normal share.
- llms.txt: one fact line.

Don't publish operational details (servers, providers, regions, addresses of the founder's nodes, or where keys are kept).

## Where it runs (private; keep out of public docs)

- **Active:** the existing founding-validator server runs the safeguard seat key. It already has the resize, the data volume and monitoring from the v47 hardening.
- **Standby:** the existing cross-region standby server stays a synced node with **no** key, as today. No resize needed.
- **Spare:** Lee's Mac keeps a full copy of the chain.
- **Failover is manual and fenced,** as in the v47 runbook: confirm the active node is really down, power it off and disable its service first, then start the key on the standby. Never have the key running on two machines at once. While the node is down only finality pauses, so there is time to do this carefully.
- **Cost:** no change from today.

## Build notes

- GRANDPA supports weighted voters natively, so the committee is the 150 drawn seats at weight 1 plus the safeguard seat at weight 450.
- The weight is a pure function of the v2 block height: 450 before block 10,512,000, 1 from then on. Apply the change at the first epoch boundary at or after that block.
- The node's doppelganger check (refuse to sign if the key is already active elsewhere) must be on for the safeguard seat.
- Revoke and replace is one call, authorized by 2 of the 3 steward keys (the same multisig as sudo, but checked by its own rule so it survives the removal of sudo). It must take effect even while finality is paused (for example when the old key is offline): apply it as a GRANDPA forced authority-set change after a fixed delay on the best chain, the same mechanism as the emergency redraw. While the key is switched off, the safeguard seat has no vote and finality runs on the drawn committee alone.
- Add to the required tests: the switch to normal weight at block 10,512,000; the safeguard node offline; the safeguard seat double-signing; an attacker holding every drawn seat; emergency redraw with the safeguard seat offline, before and after its end height; revoke and replace with the old key online, offline and actively voting; a revoke signed by only 1 steward key (rejected); a revoke after the end height (rejected); the safeguard seat's reward equal to a normal seat's.
