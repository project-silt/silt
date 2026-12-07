# Sign and verify a Silt release

A Silt download signature covers the release identifier, genesis hash, filenames and exact bytes of the software you install. A dedicated offline ML-DSA-65 key signs each distribution. Two on-chain stewards separately approve changes to the runtime of a running chain. [Runtime approvals](../../substrate/clients/RELEASE-STEWARDS.md)

## Verify a founding release

Obtain the **full release-key fingerprint**, **release identifier** and **genesis hash** through a channel you already trust. A call with a known operator works for the first launch. Save the fingerprint for future updates. A GitHub repository and a Pages site under the same account share a point of failure. Verify the verifier itself from a previously trusted checkout or an independently authenticated copy. Use Node.js with built-in ML-DSA-65 support. The commands below were tested with Node 26.5.

Place the downloads in a private directory. Keep `release.json`, `release.sig` and `release-public.pem` beside `artifacts/`. Leave that directory untouched during verification. Set the three variables below to the independently confirmed values.

```sh
node packages/silt-testnet/release_manifest.mjs verify --mainnet-genesis \
  --bundle downloads/artifacts --manifest downloads/release.json \
  --signature downloads/release.sig --public-key downloads/release-public.pem \
  --pin "$TRUSTED_RELEASE_KEY_SHA256" --release "$EXPECTED_RELEASE" \
  --expected-genesis "$EXPECTED_GENESIS_HASH"
```

A successful check prints the release identifier, file count and genesis hash. The founding-release check also compares the distributed runtime with the actual Wasm inside the raw mainnet spec. It checks both against the genesis report produced by an offline node. Start your own node with the verified spec and compare its `chain_getBlockHash(0)` result with the expected genesis before mining, connecting a wallet or signing a transaction. [Start a mainnet node](../../docs/launch.md)

For a Docker distribution, load the verified archive. Run the image identifier from the signed report so another local tag cannot change the software you use. For an unpacked wallet, select the verified `artifacts/wallet` directory in the browser. Each platform needs a tested build. The operator image includes `siltcli`. If the publisher also distributes a standalone CLI wheel, verify it in the same signed inventory before installing. [CLI installation](../silt-cli/README.md)

```sh
docker image load --input downloads/artifacts/operator.tar
export SILT_IMAGE=$(jq -er .operatorImageId downloads/artifacts/genesis-report.json)
docker image inspect "$SILT_IMAGE" --format '{{.Id}}'
```

If a check fails, resolve the difference with the publisher before installation. If the release key changes, confirm the new full fingerprint through an independent channel. After a suspected compromise, the publisher should revoke the old fingerprint through the channel where operators first established trust.

## Sign the founding release

Generate the release key once on an offline machine using OpenSSL 3.5 or later. Choose an encryption passphrase, keep an offline backup and test its recovery. The fingerprint is the SHA-256 of the public key’s DER SubjectPublicKeyInfo, printed as 64 lowercase hexadecimal characters. Only the public PEM travels with the downloads.

```sh
umask 077
openssl genpkey -algorithm ML-DSA-65 -aes-256-cbc -out release-private.pem
openssl pkey -in release-private.pem -pubout -out release-public.pem
node packages/silt-testnet/release_manifest.mjs fingerprint --public-key release-public.pem
```

Prepare the genesis and operator image with the [launch procedure](../../docs/launch.md). Build and check the wallet using the actual public HTTPS RPC and this genesis. Set `WALLET_DIST` to that verified unpacked extension. Set `EXPECTED_RELEASE` to a new release identifier that names the network and platform. Use a fresh staging directory. Include the public bootnode address and wallet RPC in `joining.txt`. After the first election, distribute the agreed election anchor in a new authenticated announcement. [Wallet build](https://github.com/project-silt/wallet/blob/main/SILT.md)

```sh
mkdir downloads && mkdir downloads/artifacts
for name in silt-mainnet.raw.json runtime.wasm genesis-report.json launch-parameters.json; do
  cp "$SILT_HOME/public/$name" downloads/artifacts/
done
cp -R "$WALLET_DIST" downloads/artifacts/wallet
docker image save --output downloads/artifacts/operator.tar "$SILT_IMAGE"
printf 'Bootnode %s\nWallet RPC %s\n' "$BOOTNODE" "$SILT_MAINNET_RPC" > downloads/artifacts/joining.txt
export GENESIS_HASH=$(jq -er .genesisHash downloads/artifacts/genesis-report.json)
node packages/silt-testnet/release_manifest.mjs prepare --mainnet-genesis \
  --bundle downloads/artifacts --release "$EXPECTED_RELEASE" --genesis-hash "$GENESIS_HASH" \
  --node operator.tar --runtime runtime.wasm --wallet wallet --genesis silt-mainnet.raw.json \
  > downloads/release.json
```

Transfer the manifest and reviewed artifact inventory to the offline signing device. Compare their hashes with independently reviewed build outputs, including the hashes of the node, runtime, wallet and raw spec. Sign the exact manifest bytes. Copy the detached signature and public key back to the distribution.

```sh
openssl pkeyutl -sign -rawin -inkey release-private.pem \
  -in downloads/release.json -out downloads/release.sig
cp release-public.pem downloads/release-public.pem
```

Perform the operator verification on the final staged distribution. Give the first operators the fingerprint, release identifier, genesis hash and announced opening through the independently trusted channel. GitHub Releases can distribute these files. Publishing on a package index is optional.

For later releases containing a successor runtime, use `prepare` and `verify` without `--mainnet-genesis`. Keep `--expected-genesis` on verification. A successor runtime deliberately differs from the code at block zero. Validators and stewards compare the proposed runtime’s BLAKE2b-256 hash with the on-chain upgrade proposal before activation. [Steward procedure](../../substrate/clients/RELEASE-STEWARDS.md)

The signing rehearsal verified 114 files, including the operator image, an extension built for the same practice genesis and the raw specification. An independent observer joined through a DNS bootnode and synchronized the same eighth block as the miner. Run the verifier tests with `node --test test/release-manifest.test.mjs`. [Release and operator observations](../mainnet/verified-release-operator.json)

## Signed explorer bundles

Use `prepare-site` and `verify-site` for a static explorer containing its pinned TLS reader. These modes use the same independently fingerprinted ML-DSA-65 verification and full file inventory with a distinct site manifest format. `verify-site` requires the expected genesis. [Build, sign and activate a private reader site](../../tools/siltapp/ops/HISTORY.md#verify-the-static-reader-before-serving)
