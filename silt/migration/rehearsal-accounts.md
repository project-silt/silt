# Lab procedure: v1 accounts to v2 (rehearsal check, V2-MIGRATION.md section 15)

These commands come from the Dec 9 lab run. `LAB` is a scratch folder. Every key, phrase and
password here is a throwaway made for the test.

## Old chain

- `LAB/chain`:
  - a `DISPOSABLE` marker file;
  - `spec.json`: the mainnet spec, with `bootNodes: []` and `codeSubstitutes {299999: test
    bridge.wasm}`;
  - `source/…/paritydb`: an APFS clone of an archive node;
  - `bin/`: the v47 lab node and `seed_archive_boundary`.
- Run everything in a `--network none` or internal Docker network. RPC listens on loopback
  only, so siltcli runs in the node container's network: `--network container:<node>`.

```sh
# siltcli v1 accounts (rc5 wheel image; password on fd 3)
siltcli --home LAB/cli --account seat --json --yes wallet create 3<unlock
# Wallet 3.x: onboarding -> Create a Silt account -> Show recovery phrase -> save the 24 words

seed_archive_boundary <tip hash> 299999 <funder account> <second account>   # synthetic 299,999
silt-sdk-node --chain spec.json ... --mine-to <funder> --mine-until 300001   # bridge, spec 47
# siltcli v1 needs SILT_RPC, SILT_GENESIS, SILT_WALLET_BIN=<v47 release>/bin/silt-wallet
siltcli --account funder --json --yes wallet transfer --dest <seat> --amount 30
siltcli --account seat   --json --yes participate
siltcli --account seat   --json --yes wallet transfer --dest <3.x address> --amount 5
seed_archive_boundary <tip hash> 399959 <funder account> <second account>
silt-sdk-node ... --mine-to <3.x address> --mine-until 399980
silt-sdk-node ... --mine-to <seat>        --mine-until 400000
```

## Declaration, export and genesis

```sh
node-subtensor seat-key generate --seat-keystore-path KS
node-subtensor v2-migration sign-declaration-pop --seat-keystore-path KS --key-hash H \
  --account <seat ss58> --old-genesis <old genesis> > pop.json
siltcli wallet import-legacy --file LAB/cli/accounts/seat/wallet.key --wallet-path W --wallet seat
siltcli seat declare --pop-file pop.json --wallet-path W --wallet seat --old-genesis <old genesis> --out decl.json
node-subtensor v2-migration verify-declarations --old-genesis <old genesis> decl.json

python3 -I export.py --rpc ... --block-hash <400000 hash> --expect-height 400000 --out export.json --pairs-out pairs.json
python3 -I genesis.py build --export export.json --params params.json --node node-subtensor --out-dir out
node-subtensor --chain out/silt-v2.raw.json --validator --seat-keystore-path KS --node-key ...
python3 -I verify_v2.py --rpc ... --export export.json --params params.json --report out/genesis-report.json \
    --expected-genesis 0x... --expected-code-sha256 ... --rebuilt-spec your-rebuild/silt-v2.raw.json
```

`params.json` has the following settings:
- `network: rehearsal`;
- the 2-of-3 multisig sudo;
- `seat_key_declarations` pointing at the file with its sha256;
- the founding seats from `base` params.

## Checks on v2

- **siltcli v2.** Run `wallet balance`, then `wallet transfer --dest … --amount <more than
  the matured balance>`, then `seat status` (it must show `Active`).
- **Silt Wallet v2.** The wallet repo's `rehearsal/legacy-account.mjs` takes the 3.x words,
  the expected address, the node, the genesis, the destination, the amount and an output
  folder. It does the following:
  1. imports the words as a legacy phrase and checks that the address matches;
  2. points the wallet at the node and checks the genesis;
  3. reads the balance;
  4. sends;
  5. reads the balance again, writing screenshots and `result.json`.
