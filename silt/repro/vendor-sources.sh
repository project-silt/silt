#!/bin/sh
# RB-5: runs inside the silt-repro image, on the same cargo volumes as the build it follows.
# Writes the build's cargo home (the registry cache and index, and the git databases of the
# forks: RaoFoundation/polkadot-sdk, gztensor/zstd-*, ...) to one archive, so a release can be
# rebuilt offline after a fork or registry disappears. `cargo vendor` can't be used: this
# workspace takes sp-crypto-hashing 0.1.0 from both crates.io and the polkadot-sdk git source.
# Deterministic: sorted names, fixed times and owners, gzip without a timestamp.
# Rebuild offline: unpack into an empty CARGO_HOME (/cargo) and set CARGO_NET_OFFLINE=true.
set -eu
cd /cargo
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - registry/cache registry/index git/db \
  | gzip -n > /out/silt-cargo-sources.tar.gz
cd /out
sha256sum silt-cargo-sources.tar.gz | tee -a SHA256SUMS
