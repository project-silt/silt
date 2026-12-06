# Node DNS transport sources

Silt's SDK uses libp2p Core 0.42. These two MIT-licensed transports use the Hickory 0.26.4 parser and resolver while retaining that Core ABI. The normal peer backend is litep2p. The SDK also compiles libp2p discovery and uses the libp2p DNS transport for telemetry.

| Local crate | Source and adaptation | Published crate SHA-256 |
| --- | --- | --- |
| libp2p-dns 0.42.0+silt.1 | DNS source from upstream 0.45.0, with package metadata targeting the SDK's Core and identity types. Silt uses the Tokio transport. | `18694695e98ff9ce26ee245fdede7cd0b4186cb793b25da3258d9c053400a291` |
| libp2p-mdns 0.46.0+silt.1 | Upstream 0.46.0 plus the Hickory record and message API changes from 0.49.0. Peer address translation follows the SDK's original version. | 0.46.0 `14b8546b6644032565eb29046b42744aee1e9f261ed99671b2c93fb140dba417`, 0.49.0 `9e82fb6db53f8ba1642bc0695ee589f7bcc1ff9028a9d068a88ee0db5b94667f` |

Crate archive hashes are from the crates.io index. Source archives include their MIT copyright notices. Remove these backports when the SDK resolves compatible, maintained crates directly. [Original SDK-era sources](https://github.com/libp2p/rust-libp2p/tree/4725f46f0d0e14f3ef4e88edc085729c1312dff6) · [Upstream Hickory integration](https://github.com/libp2p/rust-libp2p/tree/7171dce2f90c05ba7892d4ba926abb1881db27c7)

## Silt native peer transport

The local litep2p 0.17.0 fork replaces the TCP Noise handshake with mutually authenticated TLS 1.3, derives peer IDs from ML-DSA-65 public keys, and uses those IDs for discovery and Yamux sessions. The sc-network 0.62.0 fork initializes the identity before registering discovery and installs only the TCP transport. The async adapter is upstream tokio-openssl 0.6.5.

| Crate archive | SHA-256 |
| --- | --- |
| litep2p 0.17.0 | `afdc06c6cc978c1cf3d0793cebf2d99bd104ae0dd000d64f6f9c22b7ca1e9f34` |
| sc-network 0.62.0 | `e1e89620bedce4dd2e16cab6f65d34ba0b49285875c11a65319d6e2157b8c8af` |
| tokio-openssl 0.6.5 | `59df6849caa43bb7567f9a36f863c447d95a11d5903c9cc334ba32576a27eadd` |
