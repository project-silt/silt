#!/bin/sh
# Run on the Mac after the Silt client tunnel and TLS challenge router are up.
set -eu
mode=${1:-}
case "$mode" in staging|once|renewer) ;; *) echo 'usage: start-rpc-acme.sh staging|once|renewer' >&2; exit 2 ;; esac
test "${SILT_LE_ACCEPTED:-}" = yes || { echo "Set SILT_LE_ACCEPTED=yes after accepting the current Let's Encrypt Subscriber Agreement." >&2; exit 1; }
prefix=${SILT_ACME_PREFIX:-silt-mainnet}
case "$prefix" in ''|*[!a-z0-9-]*) echo "Invalid volume prefix" >&2; exit 1 ;; esac
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
image=$(docker build -q "$here/acme")
name="$prefix-acme-manager"
if test "$mode" = renewer && docker container inspect "$name" >/dev/null 2>&1; then
    test "$(docker inspect -f '{{.Image}}' "$name")" = "$image" &&
    test "$(docker inspect -f '{{index .Config.Labels "org.project-silt.acme-prefix"}}' "$name")" = "$prefix" ||
      { echo "An existing renewal container has different configuration." >&2; exit 1; }
    docker start "$name"
    exit 0
fi
# Staging never receives the production key volume or production account state.
if test "$mode" = staging; then state="$prefix-acme-staging"; else state="$prefix-acme-state"; fi
set -- --read-only --cap-drop ALL --security-opt no-new-privileges --init --pids-limit 64 \
  --tmpfs /tmp:rw,noexec,nosuid,nodev,size=8m --env SILT_LE_ACCEPTED=yes \
  --mount "type=volume,src=$state,dst=/state" --mount "type=volume,src=$prefix-acme-link,dst=/acme" \
  --label "org.project-silt.acme-prefix=$prefix"
if test "$mode" != staging; then set -- "$@" --mount "type=volume,src=$prefix-tls,dst=/tls"; fi
if test "$mode" = renewer; then
  docker run -d --name "$name" --restart unless-stopped --log-opt max-size=2m --log-opt max-file=2 "$@" "$image" "$mode"
else
  docker run --rm --name "$prefix-acme-once" "$@" "$image" "$mode"
fi
