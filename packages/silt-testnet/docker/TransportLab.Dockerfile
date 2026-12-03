# Local measurement tools. The Silt binary and Wasm come from the selected operator.
ARG SILT_OPERATOR=silt-sdk:equal-votes-v30
FROM ${SILT_OPERATOR}
RUN apt-get update -qq && apt-get install -y --no-install-recommends haproxy iproute2 \
    && rm -rf /var/lib/apt/lists/*
