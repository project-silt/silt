# Who approves a Bittensor runtime upgrade?

Bittensor's normal mainnet release starts in GitHub. The release workflow builds the runtime, promotes the same Wasm through the testing stages, and submits an on-chain proposal. CI signs for one side of a two-party deployment multisig. The other side is the chain's sudo account, controlled by a two-of-three multisig of Rao Foundation keys. Two Foundation keyholders approve the call out of band. The deployment account uses a proxy permission limited to installing runtime code. Subnet validators grade subnet work. The former Senate vote has been removed from Subtensor. [Release process](https://www.bittensor.com/docs/internals/release-process) · [Proposal implementation at v497](https://github.com/RaoFoundation/subtensor/blob/v497/.github/scripts/deploy/propose-upgrade-multisig.js#L110-L145) · [Root and governance](https://www.bittensor.com/docs/guides/validating#root-and-governance)

## Verified on Finney

| Evidence | Value |
| --- | --- |
| Finalized block checked | 9,637,118 · `0x1f4057448014fa16d397c6773a0c7b21ec477475b3184a3033070fdadcb2a362` |
| Installed runtime version | 497 |
| Installed `:code` Blake2b-256 | `0x1ef826aebed0d77300b7da09d4e3b23ad507317d72c8c01d827537643dbf2c15` |
| Release commit | `24e1fc7b12ea7ce9d390925dac602ba961997824` |
| Upgrade proposal recorded by the release | Block 9,586,950, extrinsic 11 |

At the finalized block above, `state_getRuntimeVersion` identified v497. `state_getStorageHash` for the raw `:code` key (`0x3a636f6465`) returned the same hash as the compressed Wasm in the v497 build digest. The earlier proposal block identifies when CI requested approval. The later finalized read establishes that the released bytes actually ran on Finney. Historical checks use the Finney archive endpoint. [Published build digest](https://github.com/RaoFoundation/subtensor/releases/download/v497/subtensor-digest.json) · [Proposal manifest](https://github.com/RaoFoundation/subtensor/releases/download/v497/upgrade-manifest.json) · [Official endpoints](https://www.bittensor.com/docs/concepts/network#networks-and-endpoints)

The three public signatory keys in the manifest, combined at threshold two, derive the account held in `Sudo.Key` at the checked block. Combining that account with the published CI key at threshold two derives the deployment account. Its entry in `Proxy.Proxies` on the sudo account had type 14 (`SudoUncheckedSetCode`) and zero block delay. The tagged runtime limits this proxy to `sudoUncheckedWeight(system.setCode(...))`. The sudo account also had a second proxy entry of the same type. The published workflow therefore documents one authorized deployment route. The sudo multisig itself retains root authority. [Account derivation in the release script](https://github.com/RaoFoundation/subtensor/blob/v497/.github/scripts/deploy/propose-upgrade-multisig.js#L55-L83) · [Proxy type index](https://github.com/RaoFoundation/subtensor/blob/v497/common/src/proxy.rs#L79-L83) · [Runtime call filter](https://github.com/RaoFoundation/subtensor/blob/v497/runtime/src/proxy_filters/call_groups.rs#L848-L853)
