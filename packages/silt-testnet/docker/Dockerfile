# Build from the project root with the release directory as the context:
# BUILDX_GIT_INFO=0 BUILDX_GIT_LABELS=0 docker build -f packages/silt-testnet/docker/Dockerfile -t silt-operator:v8-local dist
FROM rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94 AS build
WORKDIR /opt/silt
COPY silt-operator-testnet-v8.tar.gz /tmp/release.tar.gz
RUN echo '797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15  /tmp/release.tar.gz' | sha256sum -c - \
    && tar -xzf /tmp/release.tar.gz --strip-components=1 \
    && sha256sum --check --quiet FILES.sha256
ARG TARGETARCH
ARG CARGO_BUILD_JOBS=5
ENV CARGO_TARGET_DIR=/build-target
RUN --mount=type=cache,id=silt-v8-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=silt-v8-target-${TARGETARCH},target=/build-target,sharing=locked \
    cargo build --locked --release --manifest-path substrate/node/Cargo.toml \
    && cargo build --locked --release --manifest-path substrate/consensus/Cargo.toml --example miner_benchmark \
    && install /build-target/release/silt-node /usr/local/bin/silt-node \
    && install /build-target/release/examples/miner_benchmark /usr/local/bin/miner_benchmark

FROM python:3.12-slim-bookworm@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64
LABEL org.opencontainers.image.title="Silt operator testnet v8" \
      org.silt.archive.sha256="797d4a6a458013a88967d3d9e4491bb58a455352ada39a67be48eff474e28b15"
WORKDIR /opt/silt
COPY --from=build /opt/silt/ ./
COPY --from=build /usr/local/bin/silt-node /usr/local/bin/miner_benchmark /usr/local/bin/
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1
RUN silt-node wallet genesis --genesis testnet-spec.json \
    && python3 silt_operator.py --help >/dev/null
CMD ["python3", "silt_operator.py", "--help"]
