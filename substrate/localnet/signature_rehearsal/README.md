# Rehearsing a future signature change

Silt starts with ML-DSA-65 for its default wallets and validator signatures. This experiment asks whether a future release could introduce another signature type, rotate the elected validators' keys, and let a new node verify both periods of chain history. The alternative used here is ML-DSA-87, another parameter set in FIPS 204. It uses larger keys and signatures.

The experiment uses a disposable Docker network. The launch runtime is the frozen v30 Wasm. A separate node binary understands both signature formats, as a node syncing through such an upgrade would need to. The only test Wasm that accepts the new transaction signatures has the deliberately distinct version 30087. Neither the patch nor the upgrade authorization is included in the regular runtime build.

In the recorded run the Wasm upgrade finalized at block 49. The same signed payment that v30 had rejected transferred 0.01 SILT at block 51. The last sampled block signed with ML-DSA-65 was 64 and the first with ML-DSA-87 was 65. All six nodes agreed at 70. OpenSSL independently verified 41 prepare and commit signatures over six sampled certificates, and the runner checked exact issuance at every height from 35 through 70. [Localnet receipt](verified-localnet.json)

## What the test checks

1. Four elected validators reach NPoS using their original ML-DSA-65 keys. One funds a separately generated ML-DSA-87 account. The runner submits a transfer signed by that funded account before the upgrade and requires the runtime to reject it.
2. A test-only genesis commitment authorizes one exact Wasm hash. After the upgrade, the runner resubmits the identical signed bytes to another peer and checks the recipient's finalized balance. Substrate's transaction pool can temporarily remember a hash it rejected before the upgrade.
3. Each original validator authorizes a new independently generated session key and supplies proof of possession. At the next election of those keys the runner restarts the validators with their replacement keys. Their funding accounts stay the same.
4. A sixth node starts with an empty archive and the same first-election anchor as the original nodes. It verifies history across the upgrade. The runner checks parent hashes, transaction inclusion counts, PoW and NPoS issuance, and compares sampled state roots. Separately, OpenSSL checks each prepare and commit signature at sampled heights before and after validator rotation, including the transition boundary. The check binds each signature to its phase, chain, parent, block and historically elected key.

## Reproduce locally

Use Docker, Git, Python 3, Rust, and an OpenSSL binary with ML-DSA and signature-context support on your PATH. The helper below builds two images. Run it from the Silt repository root. Building the native v30 wallet before applying the patch keeps the ordinary localnet client independent of the test-only key format.

```sh
repo="$PWD"
lab="$(mktemp -d)"
frozen=0a8b0f72cd43d688cbe62e23f54d7598d3ffaf54
git clone --local "$repo" "$lab/v30"
git -C "$lab/v30" checkout --detach "$frozen"
cd "$lab/v30"

build_operator() {
  docker build -f packages/silt-testnet/docker/SDK.Dockerfile \
    --target default-operator --build-arg SILT_BUILD_LAUNCH_QUORUM=true \
    --build-arg SILT_BUILD_INSTANT_EXIT=true --build-arg SILT_BUILD_EQUAL_VOTES=true \
    -t "$1" .
}

build_operator silt-sdk:equal-votes-v30
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml \
  --target-dir "$lab/native"
git apply "$repo/substrate/localnet/signature_rehearsal/suite.patch"
build_operator silt-sdk:isolated-signature-rehearsal

python3 -B "$repo/substrate/localnet/signature_rehearsal/run.py" \
  --baseline "$lab/v30" --wallet "$lab/native/release/silt-wallet" \
  --output "$lab/receipt.json"
```

The runner removes its containers, disposable key volumes and Docker networks on exit. It keeps the receipt at the output path. The test checks one successor within the ML-DSA family, with a planned host rollout, an authorized runtime and coordinated validator restarts. An actual emergency retirement, a different signature family, an untrusted initial checkpoint and a rollout with operators upgrading at different times each require separate testing.

## Cross-family account transcript

The companion experiment uses OpenSSL and disposable keys from two different families. A lattice-based ML-DSA-65 key authorizes a replacement hash-based SLH-DSA-SHA2-128s key. The new key proves possession and signs a sample payment instruction referring to a finalized block from the live rehearsal. The old key signs the same instruction as a control. Verification checks that the old signature is genuine and that the successor key rejects it, along with altered block, chain, nonce and purpose. This is an offline test of account authorization. Neither the Silt runtime nor a validator processes the SLH-DSA payment instruction.

The [recorded transcript](verified-cross-family.json) contains public keys and signatures. To verify it without generating keys or running Docker, execute the following from this directory.

```sh
python3 cross_family.py verify verified-localnet.json verified-cross-family.json
```

To create another transcript tied to your own run, use the same paths as in the Docker example above.

```sh
python3 "$repo/substrate/localnet/signature_rehearsal/cross_family.py" create \
  "$lab/receipt.json" "$lab/cross-family.json"
python3 "$repo/substrate/localnet/signature_rehearsal/cross_family.py" verify \
  "$lab/receipt.json" "$lab/cross-family.json"
```
