# Off-chain post-quantum signatures: signed messages and signed HTTP requests

Status: built (Dec 10). Code:
- `primitives/hashed/src/offchain.rs` (the reference);
- the SDK: `Keypair::sign_offchain`, `keys::verify_offchain`;
- Python: `bittensor_core.Keypair.sign_offchain`, `bittensor_core.verify_offchain`,
  `bittensor.wallets.sign_message_key` / `verify_message`, `bittensor.http_auth`;
- wasm: `Keypair.signOffchain`, `verifyOffchain`.

## Why

- Silt accepts only post-quantum signers (silt/NPOS.md 6.6), so every hotkey is an ML-DSA-65 or
  Falcon account.
- Subnet neurons prove who they are to each other and to services with signed HTTP requests
  (`http_auth`), and people prove they own an account with signed messages (`wallet sign`).
- Both used to work only with sr25519 and ed25519. Without this, subnets could not authenticate
  at launch.

## Which accounts can sign

| Profile | Account | Off-chain signing |
|---|---|---|
| 5 | fixed ML-DSA-65 (the wallet default) | yes |
| 7 | fixed Falcon-512 | yes |
| 9 | fixed Falcon-1024 | yes |
| 4, 6, 8 | rotating ML-DSA-65 / Falcon | no |
| 11 | Silt v1 legacy ML-DSA-65 | no (spend it to a fixed account first) |
| — | sr25519, ed25519, ecdsa | no (Silt refuses classical signers) |

**Why rotating keys can't sign:**
- their current key is in chain state and changes with every transaction;
- an off-chain verifier would need chain state;
- a signature made today would stop matching the account tomorrow.

Use a fixed account for hotkeys.

## The proof

```text
proof = version ‖ profile ‖ public_key ‖ signature
  version   1 byte   = 0x01
  profile   1 byte   5, 7 or 9
  public_key          ML-DSA-65: 1,952 bytes | Falcon-512: 897 | Falcon-1024: 1,793
  signature           ML-DSA-65: 3,309 bytes | Falcon-512: 666 | Falcon-1024: 1,280
total: 5,263 | 1,565 | 3,075 bytes (exact; anything else is malformed)
```

- The account id is a hash of the public key, so a bare signature can't be checked against an
  SS58 address. The proof carries the public key. The verifier recomputes the account id
  from the public key and compares it with the claimed SS58 account.

## Signing

- **Domain** (the signature context) is one of:
  - `silt/msg/v1` for signed messages;
  - `silt/http/v1` for signed HTTP requests.

  Verifiers accept no other domain.
- **ML-DSA-65 (profile 5):** FIPS 204 ML-DSA-65 in pure mode, with the domain as the context
  string `ctx`. The message is the raw bytes.
- **Falcon (profiles 7, 9):** Falcon in the padded original format, over the 64-byte digest

  ```text
  SHAKE256-64("silt/falcon/v1/message" ‖ 0x02 ‖ profile ‖ compact(len(ctx)) ‖ ctx ‖ public_key ‖ message)
  ```

  where `ctx` is the domain and `compact` is the SCALE compact length (one byte, `len << 2`,
  for these domains). The code is `falcon::message_hash`.
- **Signing key:** the wallet's transaction key at index 0. It is derived from the master
  seed as for transactions (HKDF-SHA512, salt `silt/ms/v2/derive` or
  `silt/falcon/v1/derive`). It is the key whose hash is the account.
- **Randomness:** fresh randomness by default. All-zero randomness gives deterministic proofs,
  which are used for vectors.

**Why a domain:** a signature made for one purpose can never be replayed as another.
- A message signature can't authenticate an HTTP request, and the other way round.
- Neither can ever be a transaction: transactions use the contexts `silt/ms/v2/tx` and
  `silt/falcon/v1/tx`, and their own transcript domain.

## Verifying

1. Check the length, version and profile against the table above.
2. Recompute the account id:
   - `initial_commitment` (64 bytes):
     - ML-DSA-65: `SHAKE256-64("silt/ms/v2/key" ‖ 0x02 ‖ 0x04 ‖ pk)`. The `0x04` is
       deliberate: `mldsa::commitment` binds the ML-DSA key family, not the profile.
     - Falcon: `SHAKE256-64("silt/falcon/v1/key" ‖ 0x02 ‖ profile ‖ pk)`.
   - `account = blake2_256(domain ‖ 0x02 ‖ profile ‖ initial_commitment)`, where `domain` is
     `silt/ms/v2/account` for ML-DSA and `silt/falcon/v1/account` for Falcon.

   It must equal the claimed account. The SS58 checksum is checked as usual.
3. Verify the signature over the message, with the domain as the context.

No trusted "crypto type" is needed. A proof can only verify for the account its public key
hashes to, so the request can't pick a weaker scheme.

## Signed messages (`wallet sign` / `wallet verify`)

- `sign_message_key` returns `{"ss58", "signature": hex(proof)}` for a fixed key. The message
  is signed as its exact UTF-8 bytes in `silt/msg/v1`.
- `verify_message(message, signature, ss58)` recognises a proof by its exact shape and
  verifies it. A `crypto_type`, if given, must match the profile.

## Signed HTTP requests (`btauth/1` with post-quantum hotkeys)

- The payload is unchanged (newline-joined): `btauth/1`, scheme, METHOD, path, sha256(body),
  nonce, sender, receiver.
- The scheme name is `ms` (ML-DSA-65), `falcon512` or `falcon1024`, as sent in
  `X-Bittensor-Crypto`.
- `X-Bittensor-Signature` is the proof over the payload in `silt/http/v1`, in **standard
  base64** (not hex). ML-DSA-65 is about 7,020 characters. That fits common 8 KB
  per-header limits (nginx `large_client_header_buffers 4 8k`). Raise the limit if your
  proxy is stricter.
- The verifier must still take the sender's scheme from trusted configuration
  (`configure_verifier` / `expected_crypto_type`), as for classical schemes. The proof's
  profile must match it.

## Test vectors

`sdk/bittensor-core/tests/offchain_signatures.rs`:
- dev key `//Alice` (master seed `blake2_256("silt/dev-uri/v1//Alice")`);
- message `hello silt`;
- randomness all zero.

| Profile | Domain | Account | SHA-256 of the proof |
|---|---|---|---|
| fixed ML-DSA-65 | `silt/msg/v1` | `5DG1LcPnLdeyj9gxZCjJ2jry97vFEXru152QffKfmRoTMJD2` | `b7e81f02fa9adef5e75bc06e402652820d0e3a3364607a1ece90436db42e47ce` |
| fixed ML-DSA-65 | `silt/http/v1` | same | `d79263011cb0258f76343f42958c6211c7f3249b3123f8243539c912590af2bb` |
| fixed Falcon-512 | `silt/msg/v1` | `5DiatJRHLtLhUr5ip86zmxcV2jhEKgGmV7bjcMdaaKLG2xC8` | `fdd6ca0dc4b939b28483ddfdef3253c7377400addb2d1d60b1edcb5bb4cebdbc` |
| fixed Falcon-1024 | `silt/msg/v1` | `5EVcYFVGPAfnJpuJ5F6PgjcXWmRFcnVdYB5wvTbnSJXqDUCG` | `721d84bd75974a4e81c59e09bde39fd31e075fb6111fb5e83d7750d247fb5b5d` |
