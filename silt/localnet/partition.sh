#!/usr/bin/env bash
# Split the network: partition.sh "1 2 3" "4 5 6". Each node drops all traffic to and from
# the other group (iptables inside the node's own container; needs silt-p3-node:1, see
# up.sh). RPC from the host still works. heal.sh removes the rules.
set -euo pipefail
A="$1"; B="$2"
ip_of() { docker inspect -f '{{(index .NetworkSettings.Networks "silt-p3").IPAddress}}' "silt-p3-n$1"; }
block() { docker exec "silt-p3-n$1" sh -c "iptables -A INPUT -s $2 -j DROP && iptables -A OUTPUT -d $2 -j DROP"; }
for i in $A; do for j in $B; do
  block "$i" "$(ip_of "$j")"; block "$j" "$(ip_of "$i")"
done; done
echo "partitioned: [$A] | [$B]"
