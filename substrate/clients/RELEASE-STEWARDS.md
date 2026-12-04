# Operating Silt’s release keys

The release committee can authorize new runtime code and replace its own members. Anyone can run a node or relay public signed approvals. An upgrade depends on the authority recorded by the chain. Your spending wallet, validator signing key and GitHub credentials serve separate roles.

Stewards can generate keys, prepare a proposal and sign offline during mining. A node can accept the signed on-chain proposal once NPoS is active. During the mining window everyone must run software compatible with the rules in the published genesis.

## Starting with one operator

The steward-enabled runtime starts with three public ML-DSA account IDs in genesis. Two current keys must sign the same proposal. An operator can initially control all three keys and publish that fact. Keeping them on independent offline devices with separate backups means that loss of one key still leaves two usable approvals. Anyone who obtains two keys can approve a release. Keeping all copies together concentrates both risks in one place.

Generate each production key on its intended offline device. The example creates **one** new key, writes the secret to a new owner-only file and prints only its public account and prefix-42 address. The named ML-DSA wallet encrypts the seed with the password you enter. Keep the password separately and test restoring the backup before using the public account at genesis. A later steward generates their own key and shares the public account. The disposable Docker rehearsal generates fresh throwaway keys.

```sh
umask 077
siltcli --account steward wallet create
siltcli --account steward wallet show --json | jq '{account,address}' > steward-public.json
```

Build the offline executable from a reviewed checkout with `cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml --bin silt-wallet`. Put it on the signing device. The remaining commands use `silt-wallet` on the executable search path.

Before confirming a founding account, restore its seed from its independent backup on a clean offline device. Restore the named account directory into a separate wallet home. Run `siltcli --home "$RESTORED_HOME" --account steward wallet verify-backup` and enter the password. Compare the public identity with the original export before using that account in genesis. Each founding steward should confirm their identity directly with the others. Genesis checks the three identifiers and their ordering. It cannot verify that anyone retained their seeds.

Collect the three public exports and assemble them offline.

```sh
jq -s '.' first-public.json second-public.json third-public.json |
  silt-wallet steward-genesis > release-parameters.json
```

The output is a genesis parameter object with a `release_stewards` field. Its `members` field contains three sorted 32-byte account IDs encoded as JSON byte arrays, and `notice_blocks` is 57,600. The tool checks each exported address against its account and rejects duplicated identities. Merge this object into the steward-enabled runtime’s genesis parameters before generating the chain spec. The steward policy and the one-use `scheduled_upgrade` are alternative genesis configurations. [Local network configuration example](../localnet/sdk_market_soak_node.py)

## Inspect a finalized committee and draft a handoff

On an online machine, set `SILT_RPC` to your node and `SILT_GENESIS` to the genesis hash you independently verified. The helper checks the genesis and reads the release state at a single finalized block. Each listed member has a public account ID and an address. The generation identifies the current committee. The nonce identifies the next approval it can make.

```sh
release() {
  python3 substrate/clients/release_stewards.py --rpc "$SILT_RPC" --genesis "$SILT_GENESIS" "$@"
}
release status
release draft-rotation --members "$RETAINED_ADDRESS" "$NEW_FIRST_ADDRESS" "$NEW_SECOND_ADDRESS" \
  --height "$ACTIVATION_HEIGHT" > rotation.json
```

Choose a height that leaves room for both stewards to review and for the proposal to finalize. Production requires at least 57,600 blocks between inclusion and eligibility. At three seconds per block that is about 48 hours. The disposable test build uses a shorter notice. A misaddressed incoming key cannot complete the handoff. The sitting committee can cancel the pending proposal and draft a corrected one.

On each approving device, take the same `rotation.json` and inspect it independently. Match its genesis, runtime version, generation and nonce with your finalized state. Verify **all three** public addresses against the intended stewards, confirm the activation height, and compare the proposal hash with the other approver using an independent channel. The manifest can travel between devices. Keep each key file on its own device.

```sh
silt-wallet steward-inspect < rotation.json
siltcli --account steward wallet approve-release rotation.json > approval.json
```

Each of two current stewards returns their public approval as `first.json` or `second.json`. On the online machine, combine their signatures and the original request. Assembly verifies both signatures and rejects a duplicated signer.

```sh
jq -n --slurpfile req rotation.json --slurpfile a first.json --slurpfile b second.json \
  '$req[0] + {proofs:[$a[0].proof,$b[0].proof]}' | silt-wallet steward-assemble > proposal.json
```

Relay that signed extrinsic to your node. This function verifies the RPC accepted the exact bytes and checks the returned transaction hash. Use `release status` afterward to confirm finalized inclusion and compare the pending proposal hash.

```sh
submit() {
  jq -c '{jsonrpc:"2.0",id:1,method:"author_submitExtrinsic",params:[.extrinsic]}' "$1" |
    curl --fail --silent --show-error -H 'Content-Type: application/json' --data-binary @- "$SILT_RPC" |
    jq -er --arg expected "$(jq -er .extrinsic_hash "$1")" 'if .result == $expected then .result else error(tostring) end'
}
submit proposal.json
release status
```

After the proposal finalizes, each **new** steward checks the same manifest and pending hash and proves control of their own key on their offline device. Relay each acceptance using the function above. A retained steward already belongs to the current committee.

```sh
silt-wallet steward-inspect < rotation.json
siltcli --account steward wallet accept-steward rotation.json > acceptance.json
```

Once all new members have accepted and the notice period has elapsed, anyone can activate the rotation on the online machine. Verify the new generation and all three addresses at a finalized block. The departing keys lose their approval power together when that block takes effect.

```sh
silt-wallet steward-execute-rotation "$(jq -er .proposal_hash first.json)" > activate.json
submit activate.json
release status
```

## Approving a release or cancelling a proposal

Publish the reviewed runtime, reproducible build and migration results first. Prepare an upgrade request with `release draft-upgrade --wasm runtime.wasm --target-version "$NEXT_VERSION" --height "$ACTIVATION_HEIGHT" > upgrade.json`. On each reviewing device run `silt-wallet steward-hash-code runtime.wasm`. Match its BLAKE2b-256 hash against `silt-wallet steward-inspect < upgrade.json`, check the predecessor and successor versions and verify the genesis. Sign and relay with the same two-approval procedure using `upgrade.json`. Once the notice expires, any participant can deliver the approved bytes to the node. This streams the hex-encoded runtime without putting it on the command line.

```sh
silt-sdk-node encode-upgrade --runtime-wasm runtime.wasm > upgrade.hex
jq -Rc '{jsonrpc:"2.0",id:1,method:"author_submitExtrinsic",params:[.]}' upgrade.hex |
  curl --fail --silent --show-error -H 'Content-Type: application/json' --data-binary @- "$SILT_RPC" |
  jq -er '.result // error(tostring)'
release status
```

Wait for finalized state to show the successor version and an empty proposal. Check that the hash of the installed `:code` at that block equals the hash both stewards approved. A release that changes the status interface requires a matching client. The archived v23–v24 Docker procedure illustrates finalized custody checks on its own one-use genesis plan. [Historical upgrade rehearsal](../localnet/LIVE_RUNTIME_UPGRADE.md)

To cancel, use `release draft-cancel --proposal-hash "$PENDING_HASH" > cancel.json` with the current finalized nonce. Two current stewards sign and relay that request. Confirm that the pending proposal has cleared before preparing a replacement. The threshold and notice rules reside in the running runtime. Repository permissions control who can publish release materials. [Launch and governance](../../docs/launch.md)

## Rehearse a handoff locally

Run from the project root with Docker, a Rust toolchain and Python 3. The first test starts a disposable network with three founding identities and replaces two of them before proposing the successor runtime. It uses a six-block notice so the exercise finishes in minutes. The second test loads the production-policy Wasm in isolated containers and checks the 57,600-block minimum at genesis. Both write their results to a fresh local directory.

```sh
run_dir=$(mktemp -d)
docker build --provenance=false --target steward-rotation \
  -f packages/silt-testnet/docker/SDK.Dockerfile -t silt-sdk:governance-rehearsal .
cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml \
  --bin silt-wallet --target-dir "$run_dir/tools"
python3 substrate/localnet/sdk_steward_rotation.py --image silt-sdk:governance-rehearsal \
  --wallet "$run_dir/tools/release/silt-wallet" --home "$run_dir/network" --output "$run_dir/rotation.json"
python3 substrate/localnet/sdk_steward_notice.py --image silt-sdk:governance-rehearsal > "$run_dir/notice.json"
```

The three original keys and two incoming keys in this exercise are disposable. In the recorded run, the second rotation finalized at block 52 and the new signers' proposed Wasm installed at 64. The reviewed production-policy Wasm rejected six blocks and 57,599 blocks at genesis. It accepted and stored exactly 57,600 and 57,601. [Finalized changeover](../localnet/verified-sdk-v26-v27-steward-rotation.json) · [Live rehearsal and balance checks](../localnet/sdk_steward_rotation.py) · [Production notice checks](../localnet/sdk_steward_notice.py) · [Production Wasm and observed boundaries](../localnet/verified-sdk-v26-steward-notice.json)
