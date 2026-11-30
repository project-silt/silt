# Build with the Git checkout as the context. All participants run the same Wasm.
FROM rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94 AS toolchain
RUN sed -i \
        -e 's|^URIs: http://deb.debian.org/debian$|URIs: https://snapshot.debian.org/archive/debian/20261123T000000Z|' \
        -e 's|^URIs: http://deb.debian.org/debian-security$|URIs: https://snapshot.debian.org/archive/debian-security/20261123T000000Z|' \
        /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get install -y --no-install-recommends cmake=3.25.1-1 protobuf-compiler=3.21.12-3+deb12u1 \
    && rm -rf /var/lib/apt/lists/* && rustup target add wasm32v1-none
WORKDIR /src

FROM toolchain AS build
ARG TARGETARCH
ARG CARGO_BUILD_JOBS=2
ARG SILT_CACHE_INSTANCE=default
ARG CARGO_NET_OFFLINE=false
# The vendored OpenSSL build embeds wall-clock time unless a source date is
# supplied. Keep compiled dependencies from earlier recipes out of this cache.
ENV CARGO_TARGET_DIR=/target SOURCE_DATE_EPOCH=0 CARGO_NET_OFFLINE=$CARGO_NET_OFFLINE
COPY substrate ./substrate
RUN --mount=type=cache,id=silt-sdk-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-sdk-target-${TARGETARCH}-epoch0-${SILT_CACHE_INSTANCE},target=/target,sharing=locked \
    cargo build --locked --release --manifest-path substrate/sdk-node/Cargo.toml \
    && cargo build --locked --release --manifest-path substrate/clients/wallet/Cargo.toml \
    && RUSTFLAGS='--cfg substrate_runtime' cargo rustc --locked --release --target wasm32v1-none \
        --manifest-path substrate/runtime/Cargo.toml --no-default-features --features sdk --crate-type cdylib \
        -- -C link-arg=--export=__heap_base \
    && install -D /target/release/silt-sdk-node /out/bin/silt-sdk-node \
    && install -D /target/release/silt-wallet /out/bin/silt-wallet \
    && install -D /target/release/silt-custody /out/bin/silt-custody \
    && install -Dm644 /target/wasm32v1-none/release/silt_runtime.wasm /out/share/silt/runtime.wasm

FROM python:3.12-slim-bookworm@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64
ARG SILT_SOURCE_COMMIT=working-tree
LABEL org.opencontainers.image.title="Silt SDK testnet" org.opencontainers.image.revision=$SILT_SOURCE_COMMIT
WORKDIR /opt/silt
COPY --from=build /out/ /usr/local/
COPY substrate/clients/*.py ./substrate/clients/
COPY --chmod=755 substrate/clients/siltcli ./substrate/clients/siltcli
RUN ln -s /opt/silt/substrate/clients/siltcli /usr/local/bin/siltcli
COPY substrate/localnet/sdk_subnet_workload.py ./substrate/localnet/
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
CMD ["silt-sdk-node", "--help"]
