# Silt reproducible runtime build (srtool-style). See silt/REPRODUCIBLE.md.
#
# Everything that reaches the runtime wasm is pinned here or by Cargo.lock:
# - the base image by digest (rustc 1.89.0, Debian bookworm) and g++ from a dated Debian snapshot;
# - the toolchain by exact version (1.89.0, not the "1.89" channel of rust-toolchain.toml);
# - every path the compiler sees (/build, /cargo, the sysroot), remapped in build-runtime.sh.
# - the wasm profile: `production` (lto = true, codegen-units = 1), as srtool uses.
# The canonical platform is linux/amd64 (native, or emulated on Apple silicon): the same
# commit gives different wasm on linux/arm64, even with these pins (silt/REPRODUCIBLE.md).
FROM docker.io/library/rust:1.89.0-slim-bookworm@sha256:d7fc7de78bb8c1469933aeecbf801314d30d7d6e9f0578bba4cfa285bfa37fe6

ENV RUSTUP_TOOLCHAIN=1.89.0 \
    CARGO_TARGET_DIR=/target \
    WASM_BUILD_WORKSPACE_HINT=/build \
    WASM_BUILD_TYPE=production \
    SOURCE_DATE_EPOCH=0 \
    TZ=UTC \
    LC_ALL=C.UTF-8

# g++ builds binaryen (wasm-opt-sys), which compacts the wasm. Pinned to a Debian snapshot
# of the base image's date, so the compiler is the same on every machine.
# RB-8: the node build (`build.sh ... node`) also needs protoc (litep2p), clang and libclang
# (bindgen for librocksdb-sys) and make (jemalloc). The runtime wasm uses none of them, and the
# node step checks that its embedded wasm is byte-identical to the runtime-only build.
# N1 (W7 N1-5): OpenSSL 3.5.10 is built from vendor/openssl-src. Its Configure needs full Perl
# (IPC::Cmd and friends, in `perl`, not just perl-base). SOURCE_DATE_EPOCH=0 above fixes the
# "built on" date OpenSSL would otherwise embed.
RUN echo "deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/20250908T000000Z bookworm main" > /etc/apt/sources.list \
    && rm -f /etc/apt/sources.list.d/debian.sources \
    && apt-get update \
    && apt-get install -y --no-install-recommends g++ protobuf-compiler clang libclang-dev make perl \
    && rm -rf /var/lib/apt/lists/*

RUN rustup toolchain install 1.89.0 --profile minimal --component rust-src --target wasm32v1-none \
    && rustup default 1.89.0

# The registry and git checkouts live under /cargo (volumes), a fixed path on every machine.
ENV CARGO_HOME=/cargo

COPY build-runtime.sh /usr/local/bin/build-runtime
COPY vendor-sources.sh /usr/local/bin/vendor-sources
RUN chmod 0755 /usr/local/bin/build-runtime /usr/local/bin/vendor-sources

WORKDIR /build
ENTRYPOINT ["/usr/local/bin/build-runtime"]
