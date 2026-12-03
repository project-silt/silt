# A shared three-second schedule with delayed peers and one clock out of sync

Four self-backed elected validators and an archive observer ran on a disposable Docker network. Each validator sent peer traffic through a 100 ms outbound delay on both of its network interfaces. Five TCP connections between two Silt peer sockets measured 201.67–208.10 ms round trip. The observer polled its own finalized head every 50 ms. Once the network had entered nominated proof of stake, a single validator ran first with its wall clock 350 ms ahead and then with it 350 ms behind.

## What happened

All five nodes agreed on **160 consecutive finalized blocks**, heights 64 through 223. Each block issued 0.25 SILT. Each of the four validators received 10 SILT across the run, for a total of 40 SILT. Every node independently returned the same sequence of finalized block hashes and the same four individual reward credits at every height. [Per-block observations and five-node readbacks](verified-shared-slot-soak.json)

| Validator wall clock | Finalized heights | Median interval | 95th percentile | Longest interval | Empty slots |
| --- | ---: | ---: | ---: | ---: | ---: |
| 350 ms ahead | 120 | 2.987 s | 3.386 s | 5.627 s | 1 |
| 350 ms behind | 40 | 2.958 s | 3.435 s | 5.365 s | 0 |

Both intervals above four seconds were the first measured interval after a validator restart. At height 64 the initial proposer was the validator whose clock was ahead. The other validators used the first recovery round, and one slot went unused. At height 184 the original proposer succeeded and the slot followed its parent’s slot immediately. Every other height completed in its first round. The measured gaps include restarting and reconnecting the validator as well as the clock change. The validator with the offset appeared in all 160 final commit certificates.

This supports continuing to test three-second slots. All nodes ran on one machine with fixed delays, equal self-bonds and light blocks. Independent clocks, variable link delays, busy blocks and compatibility with running chains remain relevant to choosing a public default.

## How the test works

The runner measures 120 consecutive intervals with the fast clock and another 40 with the slow clock. It records any intervening blocks produced during the validator restart separately. Each block carries its slot number. That makes it possible to distinguish an unused three-second opportunity from a block that arrived at the observer late. The runner reads both voting phases in the accepted certificate and records each validator's inclusion. A peer can remain online without its signature appearing in every certificate.

At each height the runner checks that the finalized hash extends the previous observed block, slot numbers advance, and the PoW and NPoS issuance counters equal the exact scheduled amounts. It checks the four validators’ individual reward credits against the backing of the signers paid by that block. It also compares those credits with the four actual spendable balance changes over the entire run. Each of the five nodes independently reads every sampled finalized hash and the four credits at that hash. Their complete sequences must agree.

The clock fixture changes only the chosen node process’s wall clock. Each restart preserves the peer identity, database and voting journal. It verifies the shift from inside that process and records the node executable hash. Monotonic timers, the other nodes and the Docker host keep their normal clocks.

## Reproduce on a disposable network

Use the [shared-slot node and runtime fixture](shared_slots/README.md), a matching host wallet and custody helper, a Docker helper with Python and iproute2, and the pinned SDK toolchain image. The rehearsal used the locally available helper image `silt-test:local-netem`. You can build a compatible helper with `docker build -f packages/silt-testnet/docker/TransportLab.Dockerfile --build-arg SILT_OPERATOR=silt-sdk:shared-slots-v32 -t silt-test:local-netem .`. The wallet and custody binaries must be in the same directory. Choose a new output path for each run. The runner cleans up the network when it exits.

```sh
python3 substrate/localnet/cadence_rehearsal/shared_soak.py \
  --image silt-sdk:shared-slots-v32 --shaper-image silt-test:local-netem \
  --wallet "$SILT_WALLET_BIN" --steady-blocks 120 --delay-ms 100 --offset-ms 350 \
  --output shared-slot-soak.json
```

The experiment starts from a fresh genesis. Its slot-aware verifier and runtime expect a slot number in each staking header. Activating that format on an existing chain requires an agreed activation height and support for the staking history preceding it. [Experimental header rules](shared_slots/README.md) · [Earlier missed-proposer comparison](MISSED-TURN.md)
