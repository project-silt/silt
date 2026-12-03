# Run the Silt invitation testnet on separate machines

The first run is a private rehearsal with fresh practice keys and a short mining window. It tests real network delays, independent disks and recovery after one validator machine stops. The four equal validator seats need three live signatures. An observer checks the resulting chain independently.

## What to provide

| Item | What the operator needs |
| --- | --- |
| Hosts | Four always-on Linux ARM64 hosts for the four validators. Put each on a different physical machine or cloud failure domain for the outage test. A fifth host is ideal for the observer. For the first run the observer can also share one machine, or run on the Mac over the private network. Two machines suffice for a connectivity rehearsal with less outage coverage. |
| Access | One SSH alias per host that works from the coordinating machine, or a working SSH-backed Docker context per host. Provide the private IP or DNS name other peers should dial. The available account needs Docker access and a persistent volume for this project. With SSH, verify first-use host fingerprints via your provider or console. |
| Capacity | Start with 2 vCPUs, 4 GiB of RAM and 40 GiB of free SSD per validator for the short trial. These are trial allocations. Measure mining rate, disk growth and memory on the actual hosts before extending the run. A prebuilt image avoids compiling Rust on the validators. The current release build targets Linux ARM64. Indicate any x86-64 hosts so the matching build can be tested first. |
| Network | Each validator must be able to reach its peers on TCP 30333. Private IPs, a VPN, or a firewall restricted to the pilot peers suffice. Restrict administrative SSH to your management network. Keep RPC 9944 local. For a private wallet test, forward loopback RPC over SSH. A public browser wallet later needs a domain with HTTPS on an observer gateway and the matching genesis pin. |
| Authorization | Identify the hosts Silt may use, the private network to use, and when a validator may be stopped and restarted for the test. For new rented machines, supply the provider/account, region, monthly spending cap and authority to create and remove the pilot machines. For existing machines, no cloud purchase or DNS change is needed. |

Share aliases and network details only. Wallet seeds, validator keys, SSH private keys and cloud tokens stay on their respective machines. Operators generate their own signing and peer identities. The same validator key and vote journal must never be live in two processes.

## What the coordinator does

1. Check architecture, free space, clock synchronization, connectivity and Docker access. Load the supplied image archives and verify their image IDs and SHA-256 checksums on each host. The peer image runs as UID 65532. Use a dedicated writable volume at `/data` and mount the network spec read-only.
2. Create a fresh pilot configuration, measure CPU mining on the actual hosts, choose the mining start with the operators and distribute one authenticated raw spec. Compare both the file checksum and the block-zero hash. The longer invitation preview in this repository uses a fixture timestamp and requires a new genesis for an actual launch.
3. Start miners and an observer. Generate keys locally. Exchange public peer IDs, multiaddresses and wallet addresses. Fund candidates from mining and bond on-chain. The short rehearsal uses four equally backed validators. An unequal backing distribution can change whether three signatures satisfy the stake threshold.
4. Each operator reads its funded election independently. Compare the height, exact block hash and committee backing over an authenticated channel. Start finality with that shared election anchor and the existing data and journal on each machine. If the operators see two histories, keep mining and reconcile before pinning an election.
5. Check the last mining block, the first staking block, a later finalized block and total issuance from every peer. Stop one validator, verify the other three finalize, check the absent signer and its nominator receive no new signer rewards for a fully missed payout period, then restart it using its original volume. Compare hashes, supply and rewards again on the observer. Persist the receipts and actual storage and recovery measurements.

For the public-facing phase, supply a DNS name you control and identify the intended observer gateway. Expose only the wallet RPC methods behind TLS and resource limits. A private cross-host run can be completed before making that decision. [Operator commands and election verification](SDK-OPERATORS.md) · [Invitation timing](INVITATION-PILOT.md)
