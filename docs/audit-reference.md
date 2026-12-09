# Practice networks, market demo and reference ledger

> **Historical audit of the founding software.** This audit covers the founding (pre-v2) software. Features it mentions, such as NPoS elections, nominations, alpha-funded fees, fee sponsors, lot sizes, path payments, automatic buy plans and service invoices, are not part of Silt v2. In Silt v2, fees are SILT only. [How Silt v2 works](network.md)

## Findings and repairs

| Finding | Effect | Repair and verification |
| --- | --- | --- |
| A damaged or missing chain specification blocked the normal stop command on both practice launchers. | An operator trying to take a node offline during recovery could leave it running. Shutdown only needs to identify the owned containers. | The personal launcher checks its exact container and owner label. The private launcher reads the saved instance metadata and checks each requested container's label. Stopping skips chain initialization and spec restoration. Mock-Docker tests cover shutdown with the spec absent and rejection of a foreign private-network label. |
| The historical operator evidence comparator counted two copies of the same report and accepted block heights beyond a report's finalized tip. It checked only the intersection of *all* reports. | Duplicating a file could appear to corroborate a handoff. Adding a third report that omitted an optional height could hide disagreement between the first two at that height. | It checks every height shared by any two reports, rejects duplicate or unfinalized rows and requires the mining parent and first staking block in every report. It rejects duplicate reports, signing accounts and repeated source IDs. Newly initialized homes get a random public source ID. Four regression tests cover agreement, repeated evidence, invalid heights and partial overlap. |

The second repair concerns the **historical v8 operator package**. Its comparator checks the contents of supplied observations. An independent contact still has to establish who produced each file. Two reports captured on one host establish only what that host observed. A signed chain checkpoint and a public operator report have different verification procedures. [Operator comparison guide](../packages/silt-testnet/OPERATORS.md#export-and-compare-public-evidence)

## What was checked

- **Reference ledger.** Reviewed the block commit boundary, vote journal, subsidy and burn accounting, nomination and reward apportionment, funded matching, fee-sale rounding, service escrow, delivery and expiry. The JS tests cover replay, handoff, signer roles, conservation, fractional orders, admission and signed receipts. The JS ledger's saved protocols retain their historical semantics.
- **Market tools.** Traced both live and recorded books to the displayed units. The live viewer reads listings, books, fees and lot sizes at the same finalized hash. The disposable demo debits a fee on a cloned ledger, matches locked offers, checks conservation and then commits the change. Its in-memory fills and fees cannot measure live inclusion latency. The reference and viewer tests cover equal-price ordering, one-grain totals, cancellation and refused orders.
- **Operator and service scripts.** Reviewed how the personal and private launchers identify containers, keep state, pin the genesis and reopen the signer. Examined historical handoff comparison and PoW pilot observation logic, plus the SDK holder/service workflows for quote funding, accepted delivery and refunds. The Python tests exercise local fixtures and mock interfaces. No persistent chain was started for these checks.
- **Signed subnet replay.** Re-read the saved VECTOR burn and resume receipt and verified the archived work signatures. The receipt records 2.46 VECTOR burned during the pause and a 0.364443827 VECTOR miner payment on resumption. This is a replay of the original local run.

## Reading historical results

The deployable chain is the Rust SDK runtime. The historical JS v9 ledger computes each validator's full-participation share and burns the missed part when a signature is absent. The SDK's signer-based payout distributes the available reward to participating signers and their backers. The JS reference also dispatches an action and then settles its fee on a speculative block. In the SDK a valid fee can be spent even if the included business action fails. Use the SDK's actual receipts for the live fee or staking behavior. [JS reward implementation](../src/stake.mjs) · [SDK staking and fee documentation](../substrate/clients/SILTCLI.md) · [Alpha market guide](alpha-markets.md)

The personal chain and the private Docker testnet are single-host rehearsals. A successful shutdown mock does not establish recovery from loss of a host, disk or signing history. The full chain database, keys and latest signing journal belong in a consistent backup. Independent live operation and restore testing remain launch work. [Launch guide](launch.md)

## Repeat the offline checks

Run from the repository root with Node.js 24.8 or later and Python 3.

```sh
node --test test/*.test.mjs tools/market-ui/*.test.mjs
python3 -m unittest discover -s test -p 'test_*.py'
python3 substrate/localnet/graded_work_replay.py substrate/localnet/verified-sdk-vector-burn.json --verify-signatures
```

The review run passed 218 Node tests and 157 Python tests, including the six new shutdown and evidence checks. The full suites also exercise wallet and client components. These counts are for this checkout and can grow as tests are added.
