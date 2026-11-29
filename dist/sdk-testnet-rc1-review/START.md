# Silt independent testnet kit

This kit contains the Linux ARM64 image, exact raw genesis, source and two five-node local rehearsals. Get the archive digest from its distributor over an authenticated channel.

1. In this directory run `shasum -a 256 -c SHA256SUMS` (or `sha256sum -c SHA256SUMS` on Linux).
2. Load the image with `docker image load --input silt-sdk-testnet-linux-arm64.docker.tar`. Compare `docker image inspect silt-sdk:rc --format '{{.Id}}'` with `release.json`.
3. Extract `silt-sdk-testnet-source.tar.gz`. Enter `silt-sdk-testnet/` and check `shasum -a 256 -c FILES.sha256`. Start with `packages/silt-testnet/SDK-OPERATORS.md`. Participants can follow `packages/silt-testnet/SDK-HOLDERS.md`.
4. Give every operator the same supplied `silt-raw.json`. Each operator generates a new private wallet, mines and bonds SILT, and authenticates a common first-election hash with the other operators. Generate this election during **your** launch. The election and account identifiers in `acceptance.json` belong to the recorded rehearsal.

To check the supplied genesis before joining any network, run this from the directory containing `silt-raw.json`. The observer uses temporary storage and has no network access.

```sh
docker run -d --rm --name silt-genesis-check --network none \
  --mount "type=bind,src=$PWD/silt-raw.json,dst=/chain.json,readonly" \
  silt-sdk:rc silt-sdk-node --chain /chain.json --base-path /tmp/silt-observer \
  --database paritydb --sync full --no-telemetry --no-mdns
```

Once the node log shows that its JSON-RPC server is running, use the following commands to read the genesis hash and stop the observer. The hash must match `genesis_hash` in `release.json`.

```sh
docker logs silt-genesis-check
docker exec -w /opt/silt/substrate/clients silt-genesis-check python3 -c \
  'from sdk_wallet import rpc; print(rpc("http://127.0.0.1:9944", "chain_getBlockHash", [0]))'
docker stop silt-genesis-check
```

To repeat the rehearsal on one Docker host, run from the extracted source root:

```sh
python3 substrate/localnet/sdk_docker.py --image silt-sdk:rc --output my-run.json --logs my-run-logs
python3 substrate/localnet/sdk_docker.py --image silt-sdk:rc --live-reconnect-mining \
  --output my-live-run.json --logs my-live-run-logs
```

In `acceptance.json` the miners stop on their two isolated terminal blocks before the validators reconnect. In `live-mining-acceptance.json` they may continue mining if they adopt a shorter branch. Check the `handoff` and `custody_at_33` records in each file for the canonical parent and single staking payment.

Keep the validator key, latest voting journal and node database together. An observer can sync without a validator key. The independent review questions are in `packages/silt-testnet/REVIEW.md`.
