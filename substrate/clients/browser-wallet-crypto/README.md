# Silt browser signer

The offline Wasm module signs Silt transactions with ML-DSA-65. Each account uses a 32-byte seed. Its receiving address is the existing prefix-42 encoding of the Silt account ID. Historical sr25519 backup export uses public-key derivation for identity checks. The module can neither derive Bittensor recovery phrases nor sign an sr25519 transaction.

Run `./build.sh` here with Rust 1.100.0 and the `wasm32v1-none` target installed. SHA-256 of the bundled module is `b00ec6abcf2510f5a55bfc8cd04f3efb1837b539973f4b07d127562d121d87e6`.
