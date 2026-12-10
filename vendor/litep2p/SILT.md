# Silt patch to litep2p 0.9.5

**Source:** litep2p 0.9.5 from crates.io (MIT, `LICENSE`), copied unchanged except for one function.

**The change:** in `src/transport/common/listener.rs`, `AddressType::lookup_ip` builds its resolver from the system's DNS configuration (`TokioResolver::builder_tokio()`: `/etc/resolv.conf` and the hosts file). Upstream builds it from `ResolverConfig::default()`. It falls back to the upstream config only if the system config can't be read.

**Why:** upstream always queried Google Public DNS. On the litep2p backend (the node's default), `/dns4/...` bootnodes and reserved peers therefore had these problems:
- private and internal names never resolved;
- `/etc/hosts` entries and Docker container names never resolved (W6, A13 stage L, Dec 10);
- public names worked only if the host could reach 8.8.8.8.

That last point is a hidden dependency that a mainnet operator behind a firewall would hit.

**Checked on Dec 10** with two nodes and mDNS off (`--bootnodes`, and `--reserved-only` with a `/dns4` reserved peer):
- before the patch: a Docker name gave 0 peers, and nip.io (public DNS) gave 1;
- after the patch: the Docker name gives 1 peer in both modes, and nip.io still works.

**Drop this patch** when the node moves to a litep2p release that uses the system resolver.
