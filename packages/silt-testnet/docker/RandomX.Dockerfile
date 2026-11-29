ARG SILT_IMAGE=silt-operator:v8-local
FROM rust:1.100.0-bookworm@sha256:75d26c23c24cc6ea1cdabf0714a6bff8fd7bf3248716043fd7ae86dac7f41b94 AS build
RUN apt-get update && apt-get install -y --no-install-recommends cmake && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY RandomX-v1.2.3.tar.gz /tmp/RandomX.tar.gz
RUN echo '096af0bbe9d0dfeed6962c8541cd8f705a7ee2cfc2a6f433bcecc56941b720b8  /tmp/RandomX.tar.gz' | sha256sum -c - \
    && tar -xzf /tmp/RandomX.tar.gz --strip-components=1 \
    && cmake -S /src -B /build -DCMAKE_BUILD_TYPE=Release \
    && cmake --build /build --target randomx-benchmark randomx-tests --parallel 4 \
    && install -m 644 LICENSE /build/RandomX-LICENSE \
    && { cmake --version; g++ --version; } > /build/tools.txt
FROM ${SILT_IMAGE}
COPY --from=build /build/randomx-benchmark /build/randomx-tests /usr/local/bin/
COPY --from=build /build/RandomX-LICENSE /build/tools.txt /usr/local/share/randomx/
