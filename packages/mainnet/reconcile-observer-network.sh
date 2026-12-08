#!/bin/bash
# Repair shared loopback after a Docker Desktop observer restart.
set -eu
umask 077
if (( $# < 3 )); then
  echo "Usage: $0 STATE_DIRECTORY OBSERVER DEPENDENT [DEPENDENT ...]" >&2
  exit 2
fi
state_dir=$1
observer=$2
shift 2
mkdir -p "$state_dir"
docker_local() { docker --host "unix://$HOME/.docker/run/docker.sock" "$@"; }
details='{{.Id}} {{.State.Status}} {{.State.StartedAt}} {{.HostConfig.NetworkMode}}'
describe() { docker_local inspect --type container --format "$details" "$@"; }
namespace() { docker_local exec "$1" readlink /proc/self/ns/net; }

# Docker Desktop may be offline at login. launchd checks again on its next run.
if ! owner=$(describe "$observer" 2>/dev/null); then
  docker_local info --format '{{.ID}}' >/dev/null 2>&1 || exit 0
  echo "Observer $observer unavailable" >&2
  exit 1
fi
read -r owner_id owner_status owner_start owner_mode <<< "$owner"
[[ $owner_status == running ]] || exit 0
[[ $owner_mode == none ]] || { echo "$observer must use loopback-only networking" >&2; exit 1; }

# A single cheap inspect is sufficient while all container generations match.
baseline=$(describe "$observer" "$@" 2>/dev/null) || baseline=''
if [[ -n $baseline && -f $state_dir/healthy && $(cat "$state_dir/healthy") == "$baseline" ]]; then exit 0; fi
expected=$(namespace "$owner_id")
[[ $expected =~ ^net:\[[0-9]+\]$ ]] || exit 1

repair() {
  local service=$1 row id status started mode actual
  local restart_args=(--timeout 120)
  row=$(describe "$service") || return 1
  read -r id status started mode <<< "$row"
  [[ $status == running ]] || return 0
  [[ $mode == "container:$owner_id" || $mode == "container:$observer" ]] || {
    echo "$service no longer shares $observer by configuration" >&2; return 1;
  }
  actual=$(namespace "$id") || return 1
  [[ $actual != "$expected" ]] || return 0
  # Recheck both containers in case an operator is stopping or replacing one.
  [[ $(describe "$service") == "$row" && $(describe "$observer") == "$owner" ]] || return 1
  echo "$(date -u '+%FT%TZ') reattaching $service to $observer" >&2
  # These HAProxy instances only forward streams. Their old loopback is
  # already disconnected, so bound the drain time for stale peer sessions.
  case "$service" in
    silt-mainnet-peer-bridge|silt-mainnet-miner-peers) restart_args=(--signal USR1 --timeout 8) ;;
  esac
  docker_local restart "${restart_args[@]}" "$id" >/dev/null || return 1
  [[ $(namespace "$id") == "$expected" ]]
}

failed=0
for service in "$@"; do
  repair "$service" || failed=1
done
(( failed == 0 )) || exit 1
# A repair changes StartedAt. Cache only a complete pass with no concurrent change.
if [[ -n $baseline && $(describe "$observer" "$@") == "$baseline" ]]; then
  printf '%s\n' "$baseline" > "$state_dir/healthy.new"
  mv "$state_dir/healthy.new" "$state_dir/healthy"
fi
