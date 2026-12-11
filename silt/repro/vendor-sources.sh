#!/bin/sh
# RB-5: runs inside the silt-repro image. Writes every crate the build uses (crates.io and the
# git forks: RaoFoundation/polkadot-sdk, gztensor/zstd-*, ...) to one archive, so a release can be
# rebuilt after a fork or registry disappears. Deterministic: sorted names, fixed times and
# owners, gzip without a timestamp. vendor-config.toml is the cargo config that builds from it.
set -eu
cd /build
rm -rf /tmp/vendor && mkdir -p /tmp/vendor
cargo vendor --locked --versioned-dirs /tmp/vendor/vendor > /tmp/vendor/vendor-config.toml
sed -i 's#directory = "/tmp/vendor/vendor"#directory = "/vendor"#' /tmp/vendor/vendor-config.toml
cp /build/Cargo.lock /tmp/vendor/Cargo.lock
cd /tmp/vendor
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - vendor vendor-config.toml Cargo.lock \
  | gzip -n > /out/silt-vendor.tar.gz
cd /out
sha256sum silt-vendor.tar.gz | tee -a SHA256SUMS
