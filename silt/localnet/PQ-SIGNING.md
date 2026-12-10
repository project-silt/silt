# Signing on Silt test chains with post-quantum dev keys (TEST KEYS ONLY)

Silt accepts only post-quantum signers, on every chain (silt/NPOS.md 6.6). substrateinterface's
`Keypair.create_from_uri("//Alice")` is sr25519, so the runtime refuses it with
`Invalid Transaction: Custom error: 28`. Scripts sign with post-quantum dev keys instead.

## (a) Dev keys from //URIs

- A dev URI is any string that starts with `//`: `//Alice`, `//A13-3`, `//silt-tn//role//7`.
- Its 32-byte master seed is `blake2_256("silt/dev-uri/v1" ‖ uri)`. The URI is hashed as a
  whole; `//` is not a derivation path:
  - Rust: `bittensor_core::keys::dev_uri_seed(uri)`, `Keypair::from_dev_uri(uri, CRYPTO_MLDSA65_FIXED)`;
  - Python: `hashlib.blake2b(b"silt/dev-uri/v1" + uri.encode(), digest_size=32).digest()`
    (`pq.dev_seed`).
- From the master seed on, the key is derived as the wallet and siltcli derive it
  (`Keypair::from_seed(seed, CRYPTO_MLDSA65_FIXED)`: HKDF-SHA512, salt `silt/ms/v2/derive`,
  the first off-curve fixed key).
- The wallet and siltcli have no URI form for post-quantum keys; they take a mnemonic or a master
  seed. To use a dev key in them, import its master seed (`silt_pq seed //Alice`).
- Anyone can recompute these seeds. Never fund them on testnet or mainnet.
- The built-in chains fund these dev keys (`node/src/chain_spec/dev_accounts.json`):
  - `//Alice` (sudo), `//Bob` and `//Charlie`: 1,000,000 SILT each;
  - `//Dave`, `//Eve`, `//Ferdie` and each seat owner (`//One`, …): 2,000 SILT each;
  - on `silt-a13`, `//A13-1` to `//A13-8`: 10,000 SILT each;
  - the Silt v1 legacy test account `5D6FeUc…ugsH` (seed `0x01..0x20`): 1,000 SILT.
- **Dev sudo** (all built-in chains: `--dev`, `silt-npos-single`, `silt-a13`, local):
  - `//Alice`, fixed ML-DSA-65, `5DG1LcPnLdeyj9gxZCjJ2jry97vFEXru152QffKfmRoTMJD2`;
  - master seed `0x94712f2c732e47a066fde7840afd33cf016fe1c926d1273a930a7690170a73bf`;
  - source of truth: `node/src/chain_spec/dev_accounts.json`, entry `"uri": "//Alice"`;
  - tools that read `SILT_DEV_SUDO_SEED` take that hex. It is a public test seed, so it is
    safe in scripts and CI, and useless anywhere else.
- Addresses:
  - `//Alice` = `5DG1LcPnLdeyj9gxZCjJ2jry97vFEXru152QffKfmRoTMJD2`;
  - `//Bob`, `//One` and the rest are in the table.

## (b) Signing and submitting

- The signer is `silt_pq` (`sdk/bittensor-core/examples/silt_pq.rs`, built with
  `cargo build --release -p bittensor-core --example silt_pq`). It is in the rc4 binary volume
  as `/bin-vol/silt_pq`.
- It signs with the SDK's own `Client::submit`: the same code path as siltcli, with the ML-DSA
  envelope in `MultiAddress::Raw` and the carrier signature.
- silt-sg-py does not contain `bittensor_core`. Python scripts keep substrateinterface for
  queries and composing calls, then hand the call bytes to `silt_pq` (`silt/localnet/pq.py`):

```python
from pq import PqSigner, submit          # PqSigner: .ss58_address, .submit_call(url, call_hex)
alice = PqSigner("//Alice")
submit(s, alice, "Balances", "transfer_keep_alive", {"dest": to, "value": 10**9})
submit(s, alice, "Staking", "set_validator_count", {"new": 4}, sudo=True)   # Sudo.sudo(...)
```

- A `PqSigner` replaces a substrateinterface `Keypair` where a script signs.
- It has no raw `sign(bytes)`, because the runtime verifies the whole extrinsic envelope, not a
  bare signature.

**Command line:**

```sh
silt_pq address //A13-3                     # {"uri", "ss58", "crypto"}
silt_pq seed //A13-3                        # {"uri", "seed"}  (master seed)
silt_pq submit ws://host:9944 //Alice 0x<call> [--finalized]
#   {"success", "signer", "block_number", "message", "error", ...}; exit 0 only on success
```

- `SILT_PQ_CRYPTO` selects another account type: `mldsa65`, `falcon512`, `falcon512-hashed`,
  `falcon1024` or `falcon1024-hashed`.
- A `0x<64 hex>` argument in place of a URI is a master seed.

**Working example** (rc4, silt-a13: dev sudo `//Alice` pays a fresh fixed ML-DSA-65 account):

```sh
docker run --rm --network <net> -v "$PWD/silt/localnet:/w:ro" -v silt-a13-bin-rc4:/bin-vol:ro \
  silt-sg-py:1 python -c '
import sys; sys.path.insert(0, "/w")
from substrateinterface import SubstrateInterface
from pq import PqSigner, submit
s = SubstrateInterface(url="ws://<node>:9944")
alice, fresh = PqSigner("//Alice"), PqSigner("//silt-tn//fresh//1")
submit(s, alice, "Balances", "transfer_keep_alive", {"dest": fresh.ss58_address, "value": 5 * 10**9})
print(s.query("System", "Account", [fresh.ss58_address]).value["data"]["free"])'
```

## (c) Registration

| Account | Registration |
|---|---|
| Fixed ML-DSA-65, fixed Falcon-512/1024 (the default here) | none: they can sign as soon as they hold SILT |
| Rotating ML-DSA-65, rotating Falcon | `HashedAccounts.register` first, with a 0.1 SILT deposit (anyone can sponsor it) |

- The SDK's `sp_core.requires_registration` agrees. It is true only for
  `HASHED_CRYPTO_TYPES`: the classical hashed types, which are now refused, plus rotating
  ML-DSA-65 and the hashed Falcon types. It is false for `CRYPTO_MLDSA65_FIXED`.

## Classical signers: refused for the signer, not for fees

- A funded sr25519, ed25519 or ecdsa account that tries to spend is refused before any fee or
  balance check, with `InvalidTransaction::Custom(28)`.
- RPC shows it as `1010: Invalid Transaction: Custom error: 28`. A fee problem is
  `Inability to pay some fees` (`Payment`), a different error.
- The rule is exposed as:
  - the metadata constant `HashedAccounts::ClassicalSignersAllowed` (`false`);
  - `ClassicalSignerRefused` = 28 in `common/src/transaction_error.rs`.
- An ordinary account id carrying the post-quantum carrier signature (64 × `0x4d`) is refused
  the same way.

## Scripts changed to PQ signers (Dec 10)

- `a13/a13.py`, `a13/set_key.py`, `a13/add_key.sh` (`BINVOL` default `silt-a13-bin-rc4`; the
  stash address comes from `silt_pq address`);
- `attacks/c1_takeover.py`, `attacks/c1_takeover.sh`;
- `npos/staking.py`, `npos/check.py`;
- `tx.py` and `flood.sh` (the phase-3 tooling);
- shared helper: `pq.py`.
