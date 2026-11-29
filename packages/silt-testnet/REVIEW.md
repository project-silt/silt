# Independent testnet review record

Record the operator, UTC date, release checksum, executable SHA-256, genesis, public stake account, host type and peer software version. State who physically operated each node and how operators authenticated the common manifest. Independent reviewers should be able to obtain the public inputs and repeat the checks.

| Exercise | Evidence to record |
| --- | --- |
| Mining and admission | Start at empty genesis. Record mining heights, coinbase maturity, signed bond, inclusion height and elected backing. Include machines with different CPU types and note the number of miners, interval distribution and any stale work. |
| Launch agreement | Export each local candidate before configuration. Compare genesis, complete election hash and weights. Record how any initial disagreement was resolved and the time from quorum availability to the first staking block. |
| Handoff and turnover | Check last mining and first staking blocks, parent link, phase, gross issuance, existence after burns and signer set. In this short profile the first staking subsidy is 250,000,000 grains. Compare the outgoing boundary committee and the next certified block against elected stake. |
| Failover | Stop a validator, measure whether the remaining backing meets quorum and record progress. Restart with its intact signing journal. Cold-sync an observer using the agreed manifest and compare historical hashes and payouts. |
| Research and services | Have separate participants run an objective or reviewed subnet and a paid service. Record registration burn, task agreement, successful and refused work, payouts, order fills, service delivery or refund and transaction receipts. Exercise a participating wallet that holds zero SILT and record its signed fee ceiling, actual token sale and change. |
| Release review | Review consensus and signing domains, signing-journal recovery, block replay, token issuance, rounding, resource costs and operational key handling. Give each finding an affected version, impact and verification receipt after a fix. |

Attach each operator’s evidence JSON and publish the output of `python3 silt_operator.py compare FILE_A FILE_B`. Report changed binaries or genesis parameters for each run. Record missing scenarios or unresolved findings with their owner. Make a separate release decision after reviewing the evidence. A one-host rehearsal exercises the procedure. Independent operation and independent security review require additional participants.
