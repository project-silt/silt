# Build with the Git checkout as the context. All participants run the same Wasm.
ARG SILT_TOOLCHAIN_BASE=toolchain
ARG SILT_CACHED_OPERATOR_BASE=scratch
FROM rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94 AS toolchain
RUN sed -i \
        -e 's|^URIs: http://deb.debian.org/debian$|URIs: https://snapshot.debian.org/archive/debian/20261123T000000Z|' \
        -e 's|^URIs: http://deb.debian.org/debian-security$|URIs: https://snapshot.debian.org/archive/debian-security/20261123T000000Z|' \
        /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y --no-install-recommends cmake=3.25.1-1 protobuf-compiler=3.21.12-3+deb12u1 \
    && rm -rf /var/lib/apt/lists/* && rustup target add wasm32v1-none
WORKDIR /src

FROM ${SILT_TOOLCHAIN_BASE} AS build
ARG TARGETARCH
ARG CARGO_BUILD_JOBS=2
ARG SILT_CACHE_INSTANCE=default
ARG CARGO_NET_OFFLINE=false
# A plain operator or peer build targets the fresh quantum-only chain. An
# explicit true/false rebuilds the historical feature profile selected below.
ARG SILT_BUILD_LAUNCH_QUORUM=current
ARG SILT_BUILD_INSTANT_EXIT=false
ARG SILT_BUILD_EQUAL_VOTES=false
ARG SILT_BUILD_KEY_MIGRATION=false
ARG SILT_BUILD_ALIGNED_SLOTS=auto
ARG SILT_BUILD_STAKING_PAYEE=false
ARG SILT_BUILD_SUBNET_START=false
ARG SILT_BUILD_SERVING=false
ARG SILT_BUILD_PQ_GRADES=false
ARG SILT_BUILD_PRIVATE_V42=false
# The vendored OpenSSL build embeds wall-clock time unless a source date is
# supplied. Keep compiled dependencies from earlier recipes out of this cache.
ENV CARGO_TARGET_DIR=/target SOURCE_DATE_EPOCH=0 CARGO_NET_OFFLINE=$CARGO_NET_OFFLINE \
    OPENSSL_NO_VENDOR=1 OPENSSL_STATIC=0
COPY substrate ./substrate
# Cargo's reusable target cache compares source mtimes with its last build.
# A different checkout can carry older mtimes even when its source changed.
# Refresh only the copied source tree whenever Docker rebuilds this layer.
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    set -eu; \
    case "$SILT_BUILD_LAUNCH_QUORUM" in \
        current) set -- --features steward-wire; runtime_features=quantum-accounts-v32 ;; \
        false) set --; runtime_features=sdk ;; \
        true) set -- --features steward-wire; runtime_features=launch-quorum-v28 ;; \
        *) echo "SILT_BUILD_LAUNCH_QUORUM must be current, true, or false" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_INSTANT_EXIT/$SILT_BUILD_LAUNCH_QUORUM" in \
        false/*) ;; \
        true/true) runtime_features=instant-exit-v29 ;; \
        *) echo "instant exits require the launch quorum build" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_EQUAL_VOTES/$SILT_BUILD_INSTANT_EXIT" in \
        false/*) ;; \
        true/true) runtime_features=equal-votes-v30 ;; \
        *) echo "equal finality votes require the instant-exit build" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_KEY_MIGRATION/$SILT_BUILD_EQUAL_VOTES" in \
        false/*) ;; true/true) runtime_features=key-migration-v31 ;; \
        *) echo "key migration requires the equal-vote build" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_ALIGNED_SLOTS/$runtime_features" in \
        auto/quantum-accounts-v32|true/quantum-accounts-v32) runtime_features=aligned-slots-v33 ;; \
        auto/*|false/*) ;; \
        *) echo "shared slots require the current quantum account profile" >&2; exit 1 ;; \
    esac; \
    guest_link_flags=; \
    case "$SILT_BUILD_STAKING_PAYEE/$runtime_features" in \
        false/*) ;; true/aligned-slots-v33) runtime_features=staking-payee-v34; guest_link_flags="-C link-arg=--strip-all" ;; \
        *) echo "staking reward destinations require the shared-slot quantum profile" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_SUBNET_START/$runtime_features" in \
        false/*) ;; true/staking-payee-v34) runtime_features=subnet-start-v35 ;; \
        *) echo "subnet activation requires the staking-payee profile" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_SERVING/$runtime_features" in \
        false/*) ;; true/subnet-start-v35) runtime_features=serving-v36 ;; \
        *) echo "endpoint serving requires the subnet activation profile" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_PQ_GRADES/$runtime_features" in \
        false/*) ;; true/serving-v36) runtime_features=pq-grades-v37 ;; \
        *) echo "PQ grade policy requires the v36 serving profile" >&2; exit 1 ;; \
    esac; \
    case "$SILT_BUILD_PRIVATE_V42" in false) ;; true) runtime_features=private-scp-v42; set -- --features private-scp-v42,steward-wire; guest_link_flags="-C link-arg=--strip-all" ;; *) exit 1 ;; esac; \
    find substrate -type f -exec touch {} + \
    && env OPENSSL_NO_VENDOR=0 OPENSSL_STATIC=1 cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml "$@" \
    && case "$runtime_features" in private-scp-v42) set -- --features private-scp-native ;; quantum-accounts-v32|aligned-slots-v33|staking-payee-v34|subnet-start-v35|serving-v36|pq-grades-v37) set -- ;; *) set -- --features historical-sr25519 ;; esac \
    && cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml "$@" \
    && RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features --features "$runtime_features" --crate-type cdylib \
        -- -C link-arg=--export=__heap_base $guest_link_flags \
    && if [ "$runtime_features" = staking-payee-v34 ] || [ "$runtime_features" = subnet-start-v35 ] || [ "$runtime_features" = serving-v36 ] || [ "$runtime_features" = pq-grades-v37 ]; then /target/release/silt-wallet steward-hash-code /target/wasm32v1-none/release/silt_runtime.wasm; fi \
    && cargo build --locked --release --manifest-path substrate/consensus/Cargo.toml --example miner_benchmark \
    && install -D /target/release/examples/miner_benchmark /out/bin/silt-miner-benchmark \
    && install -D /target/release/silt-sdk-node /out/bin/silt-sdk-node \
    && install -D /target/release/silt-wallet /out/bin/silt-wallet \
    && install -D /target/release/silt-custody /out/bin/silt-custody \
    && install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/share/silt/runtime.wasm

# Optional predecessor for the public genesis-commitment upgrade rehearsal.
ARG SILT_BUILD_PRE_UPGRADE=false
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    case "$SILT_BUILD_PRE_UPGRADE" in false) exit 0 ;; true) ;; *) exit 1 ;; esac \
    && RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features --features pre-upgrade-v23 --crate-type cdylib \
        -- -C link-arg=--export=__heap_base \
    && install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/share/silt/pre-upgrade.wasm

# Keep the short-interval localnet Wasm out of ordinary packages. In a test image
# build-spec must explicitly select this alternate artifact to change genesis.
ARG SILT_BUILD_SHORT_REWARD_BUY=false
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    case "$SILT_BUILD_SHORT_REWARD_BUY" in false) exit 0 ;; true) ;; *) exit 1 ;; esac \
    && RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features --features localnet-reward-buy --crate-type cdylib \
        -- -C link-arg=--export=__heap_base \
    && install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/share/silt/reward-buy-localnet-12.wasm

# Optional second host binary lets one test peer deliver selected, already signed
# commit replies late. The regular node, signer and runtime stay byte-identical.
ARG SILT_BUILD_DELAYED_COMMIT=false
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    case "$SILT_BUILD_DELAYED_COMMIT" in false) exit 0 ;; true) ;; *) exit 1 ;; esac \
    && env OPENSSL_NO_VENDOR=0 OPENSSL_STATIC=1 cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml --features localnet-delayed-commit \
    && install -Dm755 /target/release/silt-sdk-node /out/share/silt/delayed-commit-node

# Ship the Debian-maintained interpreter so the OS inventory covers Python
# and its linked libraries together. Operator commands use only the stdlib.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS operator-base
RUN --mount=from=toolchain,source=/etc/ssl/certs/ca-certificates.crt,target=/tmp/bootstrap-ca.pem,readonly \
    sed -i \
        -e 's|^URIs: http://deb.debian.org/debian$|URIs: https://snapshot.debian.org/archive/debian/20261204T073000Z|' \
        -e 's|^URIs: http://deb.debian.org/debian-security$|URIs: https://snapshot.debian.org/archive/debian-security/20261204T073000Z|' \
        /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::https::CaInfo=/tmp/bootstrap-ca.pem -o Acquire::Check-Valid-Until=false update \
    && apt-get -o Acquire::https::CaInfo=/tmp/bootstrap-ca.pem -y dist-upgrade \
    && apt-get -o Acquire::https::CaInfo=/tmp/bootstrap-ca.pem install -y --no-install-recommends python3 ca-certificates \
    && dpkg --compare-versions "$(dpkg-query -W -f='${Version}' libssl3t64)" ge '3.5.10-1~deb13u1' \
    && rm -rf /var/lib/apt/lists/*

# PSF-2026-47. Drop this backport when the pinned Debian interpreter includes
# GH-150752. A distributor source update must trigger a fresh comparison.
FROM toolchain AS http-backport
COPY --from=operator-base /usr/lib/python3.13/http/client.py /tmp/http-client.py
COPY packages/silt-testnet/patches/cpython-http-client.patch /tmp/http.patch
RUN echo '1b18fda95813e7296c92bab3f3c5fec6d59ccd8cd2323a35cfa8a1bc22f8ff8b  /tmp/http-client.py' | sha256sum -c - \
    && patch --batch --fuzz=0 /tmp/http-client.py /tmp/http.patch

FROM operator-base AS peer-files
COPY --from=build /out/bin/silt-sdk-node /usr/local/bin/silt-sdk-node
# Give the exposed peer just the node and the libraries it actually loads.
# Preserve the ELF interpreter's absolute path on each target architecture.
RUN set -eu; \
    ldd /usr/local/bin/silt-sdk-node > /tmp/peer-libraries; \
    if grep -q 'not found' /tmp/peer-libraries; then cat /tmp/peer-libraries; exit 1; fi; \
    awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' /tmp/peer-libraries > /tmp/peer-paths; \
    test -s /tmp/peer-paths; \
    mkdir -p /peer/etc /peer/data /peer/tmp; \
    while read -r path; do cp -L --parents "$path" /peer; done < /tmp/peer-paths; \
    install -Dm755 /usr/local/bin/silt-sdk-node /peer/usr/local/bin/silt-sdk-node; \
    install -Dm644 /etc/ssl/certs/ca-certificates.crt /peer/etc/ssl/certs/ca-certificates.crt; \
    for package in libc6 libgcc-s1 libssl3t64 zlib1g libzstd1 ca-certificates; do cp -L --parents "/usr/share/doc/$package/copyright" /peer; done; \
    cp -r --parents /usr/share/common-licenses /peer; \
    chmod 1777 /peer/tmp; chown 65532:65532 /peer/data

FROM scratch AS peer
ARG SILT_SOURCE_COMMIT=working-tree
LABEL org.opencontainers.image.title="Silt peer" org.opencontainers.image.revision=$SILT_SOURCE_COMMIT
COPY --from=peer-files /peer/ /
COPY LICENSE NOTICE substrate/sdk-node/vendor/LICENSE-libp2p /usr/share/doc/silt/
ENV HOME=/data
USER 65532:65532
WORKDIR /data
ENTRYPOINT ["/usr/local/bin/silt-sdk-node"]
CMD ["--help"]

FROM golang:1.27.4-bookworm@sha256:ce59b41415e2524ae99926fe1f37ce48ba8c194dcbd2a56a65436cdcefa2bd34 AS rpc-tools
WORKDIR /src
COPY tools/silt-wallet/transport/ ./
RUN sh build-native.sh /out

# The private practice launcher uses native, pinned TLS on its dedicated RPC port.
FROM operator-base AS private-gateway
RUN apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y --no-install-recommends haproxy openssl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rpc-tools /out/silt-pq-origin /usr/local/bin/

FROM operator-base AS operator
ARG SILT_SOURCE_COMMIT=working-tree
LABEL org.opencontainers.image.title="Silt operator" org.opencontainers.image.revision=$SILT_SOURCE_COMMIT
COPY --from=http-backport /tmp/http-client.py /usr/lib/python3.13/http/client.py
COPY LICENSE NOTICE substrate/sdk-node/vendor/LICENSE-libp2p packages/silt-testnet/patches/LICENSE-Python /usr/share/doc/silt/
RUN python3 -m compileall -q -f /usr/lib/python3.13/http/client.py
WORKDIR /opt/silt
COPY --from=build /out/ /usr/local/
COPY --from=rpc-tools /out/ /usr/local/bin/
COPY tools/silt-wallet/apps/extension/public/silt-pq/*LICENSE.txt /usr/share/doc/silt/
COPY substrate/clients/*.py ./substrate/clients/
COPY --chmod=755 substrate/clients/siltcli ./substrate/clients/siltcli
RUN ln -s /opt/silt/substrate/clients/siltcli /usr/local/bin/siltcli
COPY substrate/localnet/sdk_subnet_workload.py ./substrate/localnet/
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
CMD ["silt-sdk-node", "--help"]

# Explicit rehearsal target. Supply the archived v24 Wasm in the named build
# context "silt-v24-release". Recompiling a predecessor can change its hash.
FROM build AS stake-layout-build
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features --features stake-layout-v25 --crate-type cdylib \
        -- -C link-arg=--export=__heap_base \
    && install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/v25.wasm

FROM operator AS stake-migration
COPY --from=silt-v24-release /runtime.wasm /usr/local/share/silt/pre-upgrade.wasm
COPY --from=stake-layout-build /out/v25.wasm /usr/local/share/silt/runtime.wasm
RUN echo '8e79b5c60ec89b356e2a483242610ee8cd588c26177d27420ecefb1e79bc4777  /usr/local/share/silt/pre-upgrade.wasm' | sha256sum -c -

# Only this rehearsal image compiles in the shorter governance notice period.
# Its genesis installs v26, which has no preauthorized successor.
FROM build AS steward-runtimes
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    set -eu; \
    cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml --features steward-wire; \
    install -Dm755 /target/release/silt-sdk-node /out/steward-node; \
    for release in 26 27; do \
      RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features \
        --features "release-stewards-v${release},localnet-steward-notice" --crate-type cdylib \
        -- -C link-arg=--export=__heap_base; \
      install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm "/out/steward-v${release}.wasm"; \
    done; \
    RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
      --manifest-path substrate/runtime/Cargo.toml --no-default-features \
      --features release-stewards-v26 --crate-type cdylib -- -C link-arg=--export=__heap_base; \
    install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/production-notice-v26.wasm

FROM operator AS steward-rotation
COPY --from=steward-runtimes /out/steward-node /usr/local/bin/silt-sdk-node
COPY --from=steward-runtimes /out/production-notice-v26.wasm /usr/local/share/silt/production-notice-v26.wasm
COPY --from=steward-runtimes /out/steward-v26.wasm /usr/local/share/silt/pre-upgrade.wasm
COPY --from=steward-runtimes /out/steward-v27.wasm /usr/local/share/silt/runtime.wasm

# Offline rehearsals reuse the verified userspace of an existing operator. The
# normal build stage supplies the node, wallet, custody helper and runtime.
FROM ${SILT_CACHED_OPERATOR_BASE} AS cached-operator
COPY --from=build /out/ /usr/local/
COPY --from=rpc-tools /out/ /usr/local/bin/
COPY tools/silt-wallet/apps/extension/public/silt-pq/*LICENSE.txt /usr/share/doc/silt/
COPY substrate/clients/*.py /opt/silt/substrate/clients/
COPY --chmod=755 substrate/clients/siltcli /opt/silt/substrate/clients/siltcli
COPY substrate/localnet/sdk_subnet_workload.py /opt/silt/substrate/localnet/

# Rebuild the v37 host binaries against a pinned operator without changing its Wasm.
FROM ${SILT_TOOLCHAIN_BASE} AS host-node-build
ARG TARGETARCH
ARG CARGO_BUILD_JOBS=2
ARG SILT_CACHE_INSTANCE=default
ARG CARGO_NET_OFFLINE=false
ENV CARGO_TARGET_DIR=/target SOURCE_DATE_EPOCH=0 CARGO_NET_OFFLINE=$CARGO_NET_OFFLINE \
    OPENSSL_NO_VENDOR=1 OPENSSL_STATIC=0
WORKDIR /src
COPY substrate/consensus ./substrate/consensus
COPY substrate/election ./substrate/election
COPY substrate/runtime ./substrate/runtime
COPY substrate/sdk-node ./substrate/sdk-node
COPY substrate/clients/wallet ./substrate/clients/wallet
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    find substrate -type f -exec touch {} + \
    && env OPENSSL_NO_VENDOR=0 OPENSSL_STATIC=1 cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml --features steward-wire \
    && cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml \
    && install -Dm755 -t /out /target/release/silt-sdk-node /target/release/silt-wallet /target/release/silt-custody

FROM ${SILT_CACHED_OPERATOR_BASE} AS host-node-operator
COPY --from=host-node-build /out/ /usr/local/bin/
COPY substrate/clients/*.py /opt/silt/substrate/clients/
COPY --chmod=755 substrate/clients/siltcli /opt/silt/substrate/clients/siltcli
COPY substrate/localnet/sdk_subnet_workload.py /opt/silt/substrate/localnet/

FROM rpc-tools AS personal-signer
WORKDIR /scp
COPY prototype/silt-scp/consensus/ ./
RUN CGO_ENABLED=0 go build -trimpath -o /out/silt-scp-slots .

FROM operator AS personal-operator
COPY --from=personal-signer /out/silt-scp-slots /usr/local/bin/

# Ordinary builds continue to ship the default runtime.
FROM operator AS default-operator
