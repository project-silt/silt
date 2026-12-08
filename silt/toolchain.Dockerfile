FROM rust:1.89-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-dev protobuf-compiler cmake pkg-config libssl-dev git && rm -rf /var/lib/apt/lists/*
RUN rustup component add rust-src clippy rustfmt && rustup target add wasm32v1-none wasm32-unknown-unknown
ENV CARGO_BUILD_JOBS=4
