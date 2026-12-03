# Verify a Silt release before installing it

A release signature binds a release identifier, the expected block-zero hash, and the names, lengths and SHA-256 hashes of the files being distributed. The signer uses an offline ML-DSA-65 release key. Node operators and wallet users can verify a staged release without contacting Silt or starting the node.

## Establish trust for the first release

The fingerprint identifies the public key that can approve Silt downloads. Before the first public launch, the publisher generates a dedicated release key offline using the commands below and keeps an encrypted backup. Publish the public key and signed files. Give operators the **full fingerprint** and intended release identifier separately, for example by calling a known operator at a number they already trust. Operators record that fingerprint and compare it when they verify the download. GitHub Pages and a repository managed by the same GitHub account share a point of failure. The local rehearsal used a disposable key.

## Who does what for each release?

The first publisher can be a single maintainer. Set up and back up the release key once, and confirm its fingerprint with the first operators. For each software release, review the exact artifacts and use the offline key to sign a fresh manifest. Keep using the same independently confirmed fingerprint until the key changes. Operators can check the signature themselves each time they install an update. A download signature authenticates the files. Activating new runtime rules on a live chain follows its own [upgrade approval procedure](../../docs/launch.md#publishing-and-approving-upgrades).

## Where people get the software

The node, runtime, genesis file and wallet can be distributed as signed release downloads. Operators can run the network from those files without a Python package index.

PyPI would be a useful additional channel for the Python CLI and subnet client libraries. Today the CLI runs from a source checkout. It calls a native `silt-wallet` executable for wallet operations, and its localnet launcher also needs the checkout and Docker. Before advertising a single install command, build the package and exercise it on each supported platform in a clean environment. Include the matching native tools or document and test their separate installation. Include the final Python distribution files in the signed release inventory. An operator who wants Silt’s release signature checked can verify the downloaded wheel with that inventory before installing the local file.

For a first Python release, the maintainer would choose an available distribution name and connect the intended repository, publishing workflow and environment to a PyPI project using Trusted Publishing. TestPyPI has separate accounts and project settings. Publish a candidate there first and check the installed CLI and subnet imports, then approve the production release. PyPI issues short-lived credentials to the authorized workflow. The Silt release-signing key stays offline. [PyPI first-project setup](https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/) · [Packaging guide to TestPyPI](https://packaging.python.org/en/latest/guides/using-testpypi/)

## Operator verification

Obtain the verifier from a previously trusted checkout or independently verified source. Use a trusted Node.js installation with ML-DSA-65 support (tested with Node 26.5). An unverified download must never supply the only copy of the verifier, the expected release identifier or the trusted key fingerprint.

1. Obtain the expected release identifier and release key fingerprint through an authenticated independent channel. For example, agree on the fingerprint in person with a known operator and record it for later releases. A fingerprint is the 64 lowercase hexadecimal characters of SHA-256 over the public key's DER SubjectPublicKeyInfo. The public PEM file can travel with the download because the verifier checks it against this pin.
2. Download the artifacts into a private staging directory. Keep the signed manifest, detached signature and public key beside the artifact directory. For an unpacked wallet, put the complete extension tree inside the artifact directory. Close programs that write there. Set the two shell variables below using the expected values you obtained independently.
3. Run the command from a trusted Silt checkout. On success it prints the release identifier, file count and expected genesis hash.

```sh
node packages/silt-testnet/release_manifest.mjs verify \
  --bundle downloads/artifacts --manifest downloads/release.json \
  --signature downloads/release.sig --public-key downloads/release-public.pem \
  --pin "$TRUSTED_RELEASE_KEY_SHA256" --release "$EXPECTED_RELEASE"
```

If the network already has an independently known genesis hash, add `--expected-genesis "$EXPECTED_GENESIS_HASH"` to check it too. Install the verified copies from that directory. If the downloadable node is a Docker image archive, verify before loading it. If the wallet is an unpacked extension, select exactly the verified wallet directory in the browser. If it is an archive, verify before extracting into an empty directory under your control. Reloading a browser-store build follows its own distribution and trust process.

Start the verified node with the signed raw chain specification and compare the block-zero hash from its local `chain_getBlockHash(0)` RPC with the verifier's output. The manifest signs the entire specification, including any embedded bootnodes. Include separately distributed bootnode lists or election anchors in the signed artifact directory and check that you select the entry for your network. A later anchor or bootnode update needs its own authenticated release or separately agreed verification. Authenticating a published bootnode address establishes who published it. Peers on a live connection still need their own authentication and block verification.

If a fingerprint or release identifier differs, obtain an authenticated correction before installation. A release-key change needs an independently confirmed new pin. After a suspected key compromise, use the original independent channel to revoke the old pin and confirm the replacement and intended release.

## Publisher procedure

Assign a unique identifier to each immutable release, including its target network and platform. The release signing key has a separate purpose from chain validator keys and runtime upgrade stewards. On an offline machine with OpenSSL 3.5 or later, generate a dedicated encrypted key, back it up securely, export its public half, and record the fingerprint with multiple operators.

```sh
umask 077
openssl genpkey -algorithm ML-DSA-65 -aes-256-cbc -out release-private.pem
openssl pkey -in release-private.pem -pubout -out release-public.pem
node packages/silt-testnet/release_manifest.mjs fingerprint --public-key release-public.pem
```

Stage the accepted node binary or its distributable image archive, the exact runtime Wasm, the wallet directory or its distributable archive, and the raw genesis specification. Supply their four distinct top-level names to the verifier. The inventory also covers additional files in the artifact directory. Use portable filenames and regular files. Keep private keys outside all release directories.

Here the artifact directory contains `silt-sdk-node`, `runtime.wasm`, `wallet/`, and `silt-raw.json`. Set `EXPECTED_RELEASE` to the reviewed release identifier and `GENESIS_HASH` to the hash seen on the accepted network. Generate the manifest from the approved local artifacts, review the snapshot and sign the exact manifest bytes offline. OpenSSL prompts for the encrypted key's passphrase.

```sh
node packages/silt-testnet/release_manifest.mjs prepare \
  --bundle downloads/artifacts --release "$EXPECTED_RELEASE" --genesis-hash "$GENESIS_HASH" \
  --node silt-sdk-node --runtime runtime.wasm --wallet wallet --genesis silt-raw.json \
  > downloads/release.json
openssl pkeyutl -sign -rawin -inkey release-private.pem \
  -in downloads/release.json -out downloads/release.sig
```

Copy only the public key to `downloads/release-public.pem`. Run the operator verification against the final staged files before distribution. Release hashes attest to the bytes the signer reviewed. Code review, reproducible builds, archival recovery, and runtime-upgrade voting each supply separate assurance. [Operator build and acceptance](SDK-OPERATORS.md) · [Runtime upgrade stewards](../../substrate/clients/RELEASE-STEWARDS.md)

## Local evidence

A disposable localnet rehearsal signed the accepted Linux ARM64 node, Wasm runtime, raw genesis and the complete browser-accepted wallet directory. OpenSSL created the signature and the independent Node.js verifier accepted all 111 files. Adding one byte to the staged wallet's background script caused verification to fail. No production signing key was created. [Recorded rehearsal](../../substrate/localnet/verified-sdk-v32-release-manifest.json) · [Rehearsal script](../../substrate/localnet/sdk_release_manifest.py)

Run the isolated signature and artifact tests with `node --test test/release-manifest.test.mjs`. To repeat the full rehearsal with the accepted Docker image installed, point the runner at the exact wallet build recorded in the [browser acceptance result](../../substrate/localnet/verified-browser-quantum-accounts-v32.json). It works in a fresh temporary directory and discards the practice signing key.

```sh
python3 substrate/localnet/sdk_release_manifest.py --wallet-dir "$ACCEPTED_WALLET_DIR" \
  --output /tmp/silt-release-check.json
```
