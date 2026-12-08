#!/usr/bin/env bash
# Stop and remove only the silt-p3-* containers and networks (and the saved state with --clean).
set -uo pipefail
cd "$(dirname "$0")"
for c in $(docker ps -a --format '{{.Names}}' | grep '^silt-p3-' || true); do docker rm -f "$c" >/dev/null; done
for n in $(docker network ls --format '{{.Name}}' | grep '^silt-p3' || true); do docker network rm "$n" >/dev/null; done
if [ "${1:-}" = "--clean" ]; then
  rm -rf state
  for v in $(docker volume ls --format '{{.Name}}' | grep '^silt-p3-data-' || true); do docker volume rm "$v" >/dev/null; done
fi
echo "silt-p3 network down"
