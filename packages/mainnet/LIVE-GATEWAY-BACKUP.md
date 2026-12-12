# Mac v1 mainnet TLS gateway: backup of the live files (Dec 12, 2026)

These are copies of the files the running v1 mainnet containers on the founder's Mac bind-mount from the working tree. Before this backup they were never committed anywhere.

| File | Mounted into | sha256 |
|---|---|---|
| packages/mainnet/tls-wallet-gateway.py | silt-mainnet-tls-gateway:/gateway.py | a34f7a57…91f8 |
| packages/silt-testnet/wallet-rpc-tls.cfg.in | silt-mainnet-tls-gateway:/wallet-template | 9b5bbd0c…f120 (the v1-rpc version, applied Dec 12 02:35 UTC) |
| packages/silt-testnet/wallet-rpc-tls.cfg.in.pre-v1-rpc | (the original template before the v1-rpc change) | bcb0d7a7…b05d |
| packages/mainnet/tls-ingress.cfg | silt-mainnet-tls-ingress:/ingress.cfg | 8b6fdef2…e1dc1e |

Note (Dec 12): the public rpc.siltnetwork.org is **not** served by this gateway. The public TLS certificate differs from this gateway's, so the public front lives elsewhere and is still being located.
