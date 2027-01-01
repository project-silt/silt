# What is post-quantum on Silt

"Post-quantum" means designed to resist a large quantum computer. It doesn't mean unbreakable: no signature scheme is proven to be.

Post-quantum today:
- **Accounts and transactions.** Every signed transaction needs an ML-DSA-65 signature (FIPS 204), or a Falcon signature for an account created as a Falcon account. The chain refuses sr25519, Ed25519 and ECDSA signers. Every signer of a multisig or proxy account follows the same rule, including the stewards.
- **Blocks and finality.** Validators sign every block and every finality vote with ML-DSA-65.
- **Links between nodes.** Every link is encrypted with TLS 1.3 and the X25519MLKEM768 key exchange. A node that doesn't support it can't connect.
- **Hidden weights by commit and reveal.** These commitments use the BLAKE2b-256 hash.
- **Release checks.** The checksum files for the node and siltcli are signed with ML-DSA-65. This protects you only if you check the signature.

Not post-quantum today:
- **Timelocked weights and commitments.** These depend on the drand beacon, which uses BLS12-381 signatures.
- **Node identities.** A node's peer ID is an Ed25519 key. A node checks a peer's ML-DSA-65 key against a known one only when it connects out to a peer whose key its operator has pinned.
- **Websites and public RPC.** siltnetwork.org, siltapp.io, console.siltapp.io, rpc.siltnetwork.org and testnet-rpc.siltnetwork.org offer post-quantum key exchange (X25519MLKEM768), but older browsers and tools can still connect without it. All web certificates use RSA or ECDSA.
- **Trust in the server you use.** Silt Wallet, Siltapp and siltcli believe the balances and prices their RPC server sends. They don't check the chain's finality signatures themselves yet.
- **Software delivery.** The Chrome Web Store, GitHub and DNS use classical cryptography that Silt doesn't control.

Limits worth knowing:
- Falcon accounts use the original Falcon design, not the standardized version (FN-DSA). ML-DSA-65 is the default.
- Account IDs are 32 bytes. Finding a second key for an existing account would take a quantum computer about 2^128 steps. Finding any two keys that share an ID would take about 2^85 steps in theory, along with an equally large quantum memory.
