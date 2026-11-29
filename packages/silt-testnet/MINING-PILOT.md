# Measure mining across independent hosts

Use this pilot to find out how a three-second target behaves on the connections and CPUs that will actually run SILT. Each operator runs their own node and exports a public JSON receipt. The pilot spec selects timed PoW v9. The packaged operator rehearsal continues to use its separate v8 spec.

## Agree on one genesis

Use the same reviewed source revision. Build the node in release mode on each platform. Record the machine model, core count, memory and the number of mining processes. Each node runs one mining thread. Measure each participating CPU with the release nonce-loop benchmark, using one thread per planned node. The command below reports completed trials and hashes per second. [RandomX comparison procedure](../../substrate/localnet/MINING.md)

```sh
cargo build --release --locked --manifest-path substrate/node/Cargo.toml
cargo run --release --locked --manifest-path substrate/consensus/Cargo.toml \
  --example miner_benchmark -- 1 1000 32768
```

Choose a UTC start at least five minutes ahead. As an initial estimate, multiply the first-stage miners’ combined measured hashes per second by three. Use an integer from 1 through 4,294,967,295. One coordinator creates **one** spec and distributes those exact bytes. Set `pilot_start` and `pilot_difficulty` to your agreed values.

```sh
python3 mining_pilot.py create --start "$pilot_start" --difficulty "$pilot_difficulty" --out pilot-spec.json
silt-node wallet genesis --genesis pilot-spec.json
```

Compare both the printed file SHA-256 and the genesis hash among all operators. An example UTC format is `2027-01-15T18:00:00Z`. Start miners at or after the agreed time. Keep the published spec and a fresh node directory for this pilot. The first 192 blocks are for observation. The configuration schedules the first eligible election at 208, the next election at 216 and the earliest terminal mining checkpoint at 224. Those heights and the inherited maturity, bond and quorum settings are rehearsal inputs.

## Collect one receipt per host

Run from the operator kit directory. Set `node_binary` to the release binary and `node_home` to a fresh private directory. Replace the peer hostname with the actual reachable peer endpoint. Each participant should have working routes to the rest of the pilot. An observer can pass `--observer` to `init`. Start the node with mining off.

```sh
python3 silt_operator.py --home "$node_home" init --node "$node_binary" --spec pilot-spec.json \
  --peer-listen 0.0.0.0:30333 --peer peer-b.example:30333
python3 silt_operator.py --home "$node_home" run --interval-ms 50
```

In a second terminal on each host, start the collector **before block 1**. Give each host a distinct public alias. Supply `--clock-error-ms N` only when you have a defensible bound for that host's UTC clock error through the run. Keep your clock synchronization measurements with the receipt. The collector uses monotonic time for local intervals even when that flag is omitted.

```sh
python3 mining_pilot.py observe --node "$node_binary" --spec pilot-spec.json \
  --port 9944 --label "$public_alias" --out "$public_alias-mining.json"
```

Use a third terminal for the stage changes. Record the observed change heights, active miners, hardware, connection type and outages. The 50 ms authoring interval limits the extra wait before starting the next search. The timed PoW rule targets 3,000 ms.

| After observed height | Action |
|---:|---|
| 0, at start time | Group A runs `python3 silt_operator.py --home "$node_home" mine-on`. |
| 48 | Group B runs the same command and joins A. |
| 96 | Group B runs `python3 silt_operator.py --home "$node_home" mine-off`. Group A keeps mining. |
| 144 | Group B rejoins. |
| 198 | Collectors can export through height 192 with six successor blocks. Check that every collector has finished before stopping nodes or proceeding to the handoff. |

Each stage contains three 16-interval adjustment windows. Run additional pilots if the stages show unstable tails. The default collector timeout is one hour. A timeout writes an explicitly incomplete receipt. Allow longer with `--seconds` when the first-stage hash rate is uncertain. Operators who continue through the elected handoff can export the first PoS payout and validator evidence with the operator helper. [Handoff procedure](OPERATORS.md)

## Compare results

```sh
python3 mining_pilot.py compare site-a-mining.json site-b-mining.json --out pilot-comparison.json
```

Each receipt records the build digest supplied by the operator, genesis, spec digest, canonical block hashes, cumulative work, difficulty, timestamps, first local observation times and missed polls. The collector checks the observed genesis against the supplied spec and release binary, follows parent links and recomputes every retarget and work total. It reports phase means, medians, p95s and maxima. Effective chain work per second uses only consecutively observed canonical blocks. Compare the stage means with three seconds and examine tails during arrivals and departures. The measurement includes local scheduling and RPC delay.

The comparison reports disagreements at specific canonical heights. Six successor blocks give a PoW depth, and `finalizedAtSampling` separately records certificate finality. A displaced tip is a block that an observer actually saw at its local head and that was missing at the same height in its export. Counts miss unobserved stale blocks and interrupted searches. A common first-seen spread across hosts measures observation delay and includes polling and clock error. It is reported only when every host provided a clock bound. The receipt hashes support later comparison; the operators establish authorship separately.

Use distribution by CPU, independent operator count, sustained participating hash rate and inter-host delays to evaluate a proposed mining duration. Use observed reorganization depths and losses of quorum to evaluate maturity, bond and handoff proposals. A short pilot cannot establish adversarial reorganization probability, economic independence, or a production-safe threshold. The local smoke test used two processes on one host. [Collector verification](../../substrate/localnet/verified-mining-pilot-kit.json)
