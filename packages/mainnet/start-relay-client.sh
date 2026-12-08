#!/bin/bash
# Start the Mac's outbound tunnel. The node remains in its loopback-only namespace.
set -euo pipefail
umask 077
die() { echo "silt-relay: $*" >&2; exit 1; }
if [[ ${1:-} == --pq ]]; then shift; fi
[[ $# == 3 || $# == 4 ]] || die "usage: bash start-relay-client.sh [--pq] HOST TUNNEL_PRIVATE_KEY KNOWN_HOSTS [IMAGE_ID]"
host=$1
[[ $host =~ ^[A-Za-z0-9][A-Za-z0-9.-]*$ ]] || die "use the verified IPv4 address or DNS name"
identity=$2
known=$3
[[ $identity == /* && -f $identity && ! -L $identity && $identity != *,* && $identity != *.pub ]] \
  || die "supply the absolute path of the dedicated tunnel private key"
[[ -r $known && -f $known ]] || die "supply the host-key file verified for this server"
case "$(stat -f '%Lp' "$identity")" in 400|600) ;; *) die "tunnel key needs mode 400 or 600" ;; esac

# Immutable ID of the OpenSSH container exercised in the isolated Apple Silicon
# rehearsal. Other systems must supply an independently reviewed local image ID.
image=${4:-sha256:ede02372ced8f5810132e62452e53225a6774026644944ac024e575bd5e2833a}
[[ $image =~ ^sha256:[0-9a-f]{64}$ ]] || die "supply the reviewed full Docker image ID"
[[ $(docker image inspect --format '{{.Id}}' "$image") == "$image" ]] || die "reviewed SSH client image missing locally"
name=${SILT_RELAY_CLIENT_NAME:-silt-mainnet-tunnel}
volume=${SILT_RELAY_LINK_VOLUME:-silt-mainnet-link}
state=${SILT_RELAY_CLIENT_HOME:-$HOME/.silt/mainnet-relay}
[[ $state == /* && $state != *,* && ! -L $state ]] || die "choose a private absolute client state path"
mkdir -p -m 700 "$state"
[[ $(stat -f '%u:%Lp' "$state") == "$(id -u):700" ]] || die "client state directory must belong to you with mode 700"
tempdir=$(mktemp -d "$state/.prepare.XXXXXXXX")
trap 'rm -rf -- "$tempdir"' EXIT

# Match hashed and ordinary known_hosts records, discard unrelated hosts, and
# keep the verified public Ed25519 server key in a dedicated bind-mounted file.
ssh-keygen -F "$host" -f "$known" > "$tempdir/matches" || die "no saved host key for $host"
if grep -q '^@revoked ' "$tempdir/matches"; then die "a matching server key is revoked"; fi
awk -v host="$host" '$2 == "ssh-ed25519" { print host, $2, $3 }' "$tempdir/matches" | sort -u > "$tempdir/pin"
[[ $(awk 'END {print NR}' "$tempdir/pin") == 1 ]] || die "expected one distinct verified Ed25519 host key"
ssh-keygen -lf "$tempdir/pin" >/dev/null
pin="$state/known_hosts"
if [[ ! -e $pin && ! -L $pin ]]; then
  ln "$tempdir/pin" "$pin" || die "could not create the pinned host-key file"
fi
[[ -f $pin && ! -L $pin ]] && cmp -s "$tempdir/pin" "$pin" || die "saved relay pin differs; verify the host key before any change"
gateway=${SILT_PQ_TUNNEL_CONTAINER:-silt-pq-tunnel}
network="container:$(docker inspect --type container --format '{{.Id}}' "$gateway")"
route=(-o Hostname=127.0.0.1 -o Port=12222 -o "HostKeyAlias=$host")
digest=$(printf '%s\n' v1 "$image" "$host" "$identity" "$pin" "$volume" "$network" "$(cat "$pin")" | shasum -a 256 | awk '{print $1}')
label=org.project-silt.relay-client
if docker container inspect "$name" >/dev/null 2>&1; then
  [[ $(docker inspect -f "{{index .Config.Labels \"$label\"}}" "$name") == "$digest" ]] || die "existing container has a different relay configuration"
  docker start "$name" >/dev/null
  echo "Relay client running: $name"
  exit 0
fi
if docker volume inspect "$volume" >/dev/null 2>&1; then
  [[ $(docker volume inspect -f '{{.Driver}} {{len .Options}}' "$volume") == 'local 0' ]] || die "relay socket volume must be an ordinary local Docker volume"
else
  docker volume create "$volume" >/dev/null
fi

# Only the dedicated key and one host pin enter this container. DAC_OVERRIDE
# lets OpenSSH read the 0600 macOS-owned bind mount and connect to Unix sockets.
# Restrict the image to a read-only root filesystem and publish no ports.
docker run -d --name "$name" --label "$label=$digest" --init \
  --network "$network" --restart unless-stopped --read-only --user 0:0 \
  --cap-drop ALL --cap-add DAC_OVERRIDE --security-opt no-new-privileges --pids-limit 32 \
  --log-opt max-size=2m --log-opt max-file=2 \
  --mount "type=bind,src=$identity,dst=/tunnel-key,readonly" \
  --mount "type=bind,src=$pin,dst=/relay-hosts,readonly" \
  --mount "type=volume,src=$volume,dst=/run/silt-link,readonly" \
  --entrypoint /bin/sh "$image" -c '
    child=
    trap '\''[ -z "$child" ] || kill "$child" 2>/dev/null; exit 0'\'' INT TERM
    while :; do
      "$@" & child=$!
      wait "$child" || :
      sleep 10 & child=$!
      wait "$child" || :
    done
  ' relay-loop /usr/bin/ssh -nNT -F /dev/null -o BatchMode=yes -o IdentitiesOnly=yes \
  -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile=/relay-hosts \
  -o HostKeyAlgorithms=ssh-ed25519 -o UpdateHostKeys=no -o ForwardAgent=no \
  -o ConnectTimeout=12 -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=3 \
  "${route[@]}" -i /tunnel-key -R 127.0.0.1:13033:/run/silt-link/peer.sock \
  -R 127.0.0.1:18443:/run/silt-link/rpc.sock "silt-tunnel@$host" >/dev/null
echo "Started $name. Check both loopback listeners on the relay to confirm authentication."
