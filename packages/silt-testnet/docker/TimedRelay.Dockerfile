# Fetch the hash-pinned abi3 wheel separately. The operator image has no pip.
ARG SILT_SDK_IMAGE=silt-sdk:quantum-accounts-v32
FROM python:3.12-slim-trixie@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016 AS wheel
RUN printf '%s\n' 'bittensor-core==0.1.14 --hash=sha256:ff93c07ebe2f0836e42117951ffad2a341469f6026b812d8d3b4a331ad2f5924 --hash=sha256:cce885dd2f316eccc354a0c80ab822b8b147c876a185318791b661a079b96459' \
    | python -m pip install --target /relay-wheel --no-compile --no-cache-dir --only-binary=:all: --no-deps --require-hashes -r /dev/stdin
FROM ${SILT_SDK_IMAGE}
COPY --from=wheel /relay-wheel /opt/relay-wheel
ENV PYTHONPATH=/opt/relay-wheel
ENTRYPOINT ["siltcli"]
