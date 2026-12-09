#!/usr/bin/env bash
# Undo partition.sh: flush the drop rules in every running node.
set -uo pipefail
for c in $(docker ps --format '{{.Names}}' | grep '^silt-p3-n' || true); do
  docker exec "$c" sh -c 'iptables -F INPUT; iptables -F OUTPUT' 2>/dev/null || true
done
echo "healed"
