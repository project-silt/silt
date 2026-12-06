# Used only for the isolated SSH relay rehearsal. The test supplies one-time keys.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update -qq && apt-get install --no-install-recommends -y openssh-client openssh-server python3 \
    && rm -f /etc/ssh/ssh_host_* && rm -rf /var/lib/apt/lists/*
