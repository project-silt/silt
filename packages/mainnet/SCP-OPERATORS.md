# Running Silt through the SCP cutover

Install this release before block 300,000. It uses the original mainnet genesis, carries forward the signed v2 bootnodes and schedules the v45 runtime. Mining ends at 400,000. The launcher reads the canonical hash at that height from the local node, verifies the PoW seal and on-chain founding commitment, and saves the hash before starting SCP on the same database.

## Verify and install

Use the manifest SHA-256 supplied by the founder over an independently trusted channel. Obtain the verification script from your trusted checkout at `packages/mainnet/sign-scp-release.py`. The distribution files are `release.json`, `release.sig`, `release-public.pem` and `operator.tar.gz`. In a new release directory, with OpenSSL supporting ML-DSA-65, run the following commands using the actual manifest fingerprint.

```sh
python3 /path/to/sign-scp-release.py verify-archive "$MANIFEST_SHA256" --bundle "$PWD"
tar -xzf operator.tar.gz
python3 /path/to/sign-scp-release.py verify "$MANIFEST_SHA256" --bundle "$PWD"
```

The package includes native x86-64 and ARM64 Linux binaries. The launcher uses Python 3.9 or later and expects an archive database with historical state and block bodies. Use an existing archive after stopping its node cleanly, or sync a fresh archive before the bridge. Retain the operator state and signing journals on persistent storage. Allow disk space for archive growth. The local RPC uses loopback port 9944. The peer listener uses TCP port 30333.

## Start a node

For a founding validator, set the three shell variables below to the intended archive base path, persistent operator directory and encrypted voting key file. The launcher prompts for the wallet passphrase in the terminal. It checks that the key matches the public founding identity in the release.

```sh
python3 artifacts/run-scp-node.py --base-path "$NODE_BASE" --state "$OPERATOR_STATE" --key "$VOTING_KEY"
```

For a non-voting observer, omit `--key`. To preserve an existing mining payout, add `--mine-to "$MINING_ADDRESS"` on the mining node. A subsequent bonded validator adds `--join` when using its own voting key. Use separate state directories and a unique voting key per active signer. Preserve an existing bootnode’s network identity when moving its database.

After the bridge and before the final mining block, fund the founding account with 10 SILT plus the transaction fee and submit its participation bond using an SCP-capable client. Check inclusion in the canonical chain. The release signature authorizes the software. The account owner authorizes the permanent bond separately. The founding validator must be online for the first SCP block.

## Restarts and backups

The launcher restarts a crashed node or signer and retains its voting journal. A complete host reboot requires re-unlocking the wallet. A service manager can supply the passphrase via an inherited private file descriptor selected with `--password-fd`. Keep the credential out of command-line arguments and logs. Stop the previous signer before moving its key. Back up the database and signing state consistently. Restore the latest signing journals before starting the replacement.

With one eligible account, the chain waits for it to return. With two, both must vote. At a larger roster size the threshold is the smallest integer strictly greater than two thirds. A vote can earn a share when included by H+2, paid at H+3. The release rehearsal records the observed founder handoff, admission, restarts and payments in `rehearsal.json`.
