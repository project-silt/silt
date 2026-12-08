#!/bin/bash
# Run as root on the dedicated Ubuntu relay, with the tunnel PUBLIC key and the
# shipped relay-public.cfg. The miner, wallet, and SSH client run elsewhere.
set -euo pipefail
umask 077
export PATH=/usr/sbin:/usr/bin:/sbin:/bin

die() { echo "silt-relay: $*" >&2; exit 1; }
if [[ ${1:-} == --pq ]]; then shift; fi
[[ $EUID == 0 && $# == 2 ]] || die "usage (as root): bash install-public-relay.sh [--pq] tunnel.pub relay-public.cfg"
[[ -r "$1" && -r "$2" ]] || die "both inputs must be readable"
exec 9>/run/silt-relay-install.lock
flock -n 9 || die "another relay installation is running"
work=$(mktemp -d /run/silt-relay-install.XXXXXXXX)
dir=/etc/silt-relay
unit=/etc/systemd/system/silt-relay.service
policy=/etc/ssh/sshd_config.d/30-silt-relay.conf
user=silt-tunnel
created=()
made_user=0
made_dir=0
ssh_reload=0
new_start=0
new_enable=0

cleanup() {
  code=$?
  trap - EXIT
  if (( code )); then
    set +e
    (( new_start )) && systemctl stop silt-relay.service
    (( new_enable )) && systemctl disable silt-relay.service >/dev/null
    for path in "${created[@]}"; do rm -f -- "$path"; done
    (( made_dir )) && rmdir "$dir"
    (( made_user )) && userdel "$user"
    systemctl daemon-reload
    if (( ssh_reload )); then /usr/sbin/sshd -t && systemctl reload ssh.service; fi
  fi
  rm -rf -- "$work"
  exit "$code"
}
trap cleanup EXIT

# Only the public algorithm and key blob become authorized_keys. Reject other
# formats, multiple identities, and options supplied by the caller.
awk 'NR == 1 && $1 == "ssh-ed25519" && NF >= 2 {print $1, $2; valid=1}
     END {exit !(NR == 1 && valid)}' "$1" > "$work/key" || die "supply one Ed25519 public tunnel key"
ssh-keygen -lf "$work/key" >/dev/null || die "invalid public key"
source_rule='from="127.0.0.1",'
printf '%srestrict,port-forwarding,permitlisten="127.0.0.1:18443",permitlisten="127.0.0.1:13033" %s\n' \
  "$source_rule" "$(cat "$work/key")" > "$work/authorized_keys"
cp "$2" "$work/relay.cfg"

cat > "$work/sshd.conf" <<'EOF'
# Managed by the Silt relay installer.
Match User silt-tunnel
    AuthenticationMethods publickey
    PubkeyAuthentication yes
    PasswordAuthentication no
    KbdInteractiveAuthentication no
    AuthorizedKeysFile /etc/silt-relay/authorized_keys
    AllowTcpForwarding remote
    AllowStreamLocalForwarding no
    AllowAgentForwarding no
    X11Forwarding no
    PermitTTY no
    PermitTunnel no
    PermitUserRC no
    PermitOpen none
    PermitListen 127.0.0.1:13033 127.0.0.1:18443
    GatewayPorts no
    MaxSessions 0
Match all
EOF
cat > "$work/unit" <<'EOF'
[Unit]
Description=Silt public TCP relay
After=network.target

[Service]
DynamicUser=yes
ExecStartPre=/usr/sbin/haproxy -c -f /etc/silt-relay/relay.cfg
ExecStart=/usr/sbin/haproxy -db -f /etc/silt-relay/relay.cfg
Restart=on-failure
RestartSec=3s
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
PrivateTmp=yes
ProtectSystem=strict
ProtectHome=yes

[Install]
WantedBy=multi-user.target
EOF

# A rerun accepts the exact managed files. Refuse to adopt or overwrite an
# existing service, key, or Match rule with different contents.
check_file() {
  if [[ -e "$2" || -L "$2" ]]; then
    [[ -f "$2" && ! -L "$2" && $(stat -c '%u:%g:%a' "$2") == 0:0:644 ]] && cmp -s "$1" "$2" \
      || die "existing file differs or has unexpected ownership/permissions: $2"
  fi
}
check_file "$work/unit" "$unit"
check_file "$work/sshd.conf" "$policy"
if [[ -e "$dir" || -L "$dir" ]]; then
  [[ -d "$dir" && ! -L "$dir" && $(stat -c '%u:%g:%a' "$dir") == 0:0:755 && -f "$dir/relay.cfg" ]] \
    || die "unexpected existing $dir"
fi
check_file "$work/relay.cfg" "$dir/relay.cfg"
check_file "$work/authorized_keys" "$dir/authorized_keys"
if getent passwd "$user" >/dev/null; then
  [[ -f "$dir/authorized_keys" && $(getent passwd "$user" | cut -d: -f5-7) == 'Silt relay tunnel:/nonexistent:/usr/sbin/nologin' ]] \
    || die "tunnel account already exists and is not managed here"
fi
if [[ ! -f "$unit" ]]; then
  [[ -z $(systemctl show -p FragmentPath --value silt-relay.service) ]] || die "another Silt service is present"
fi
systemctl is-active --quiet ssh.service || die "active Ubuntu ssh.service required"
active=0
systemctl is-active --quiet silt-relay.service && active=1
if (( ! active )) && [[ -n $(ss -H -lnt '( sport = :443 or sport = :30333 )') ]]; then
  die "443 or 30333 is already in use"
fi
/usr/sbin/sshd -t
read -r client _ local_ip local_port <<< "${SSH_CONNECTION:-127.0.0.1 0 127.0.0.1 22}"
effective() { /usr/sbin/sshd -T -C "user=$1,host=$client,addr=$client,laddr=$local_ip,lport=$local_port"; }
effective root > "$work/root-before"
if [[ ! -x /usr/sbin/haproxy ]]; then
  apt-get update
  DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends haproxy
fi
/usr/sbin/haproxy -c -f "$work/relay.cfg"

write_new() {
  if [[ ! -f "$2" ]]; then
    created+=("$2")
    install -o root -g root -m 0644 "$1" "$2"
  fi
}
if [[ ! -d "$dir" ]]; then install -d -m 0755 "$dir"; made_dir=1; fi
if ! getent passwd "$user" >/dev/null; then
  useradd --system --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin \
    --comment 'Silt relay tunnel' "$user"
  made_user=1
fi
write_new "$work/authorized_keys" "$dir/authorized_keys"
write_new "$work/relay.cfg" "$dir/relay.cfg"
write_new "$work/unit" "$unit"
write_new "$work/sshd.conf" "$policy"

/usr/sbin/sshd -t
effective root > "$work/root-after"
cmp -s "$work/root-before" "$work/root-after" || die "effective administrator SSH configuration changed"
effective "$user" > "$work/tunnel"
for setting in 'authenticationmethods publickey' 'pubkeyauthentication yes' \
  'authorizedkeysfile /etc/silt-relay/authorized_keys' 'allowtcpforwarding remote' \
  'allowstreamlocalforwarding no' 'allowagentforwarding no' 'x11forwarding no' \
  'permittty no' 'permittunnel no' 'permituserrc no' 'passwordauthentication no' \
  'kbdinteractiveauthentication no' 'permitopen none' 'gatewayports no' 'maxsessions 0'; do
  grep -Fxq "$setting" "$work/tunnel" || die "ineffective tunnel policy: $setting"
done
grep -Fxq 'permitlisten 127.0.0.1:13033 127.0.0.1:18443' "$work/tunnel" || die "unexpected forwarding ports"
systemctl daemon-reload
if ! systemctl is-enabled --quiet silt-relay.service; then
  new_enable=1
  systemctl enable silt-relay.service
fi
if (( ! active )); then new_start=1; systemctl start silt-relay.service; fi
for attempt in 1 2 3 4 5; do
  if [[ -n $(ss -H -lnt 'sport = :443') && -n $(ss -H -lnt 'sport = :30333') ]]; then break; fi
  sleep 1
done
systemctl is-active --quiet silt-relay.service && [[ -n $(ss -H -lnt 'sport = :443') && -n $(ss -H -lnt 'sport = :30333') ]] \
  || die "relay did not open both listeners"
ssh_reload=1
systemctl reload ssh.service
echo 'Relay listening on TCP 443 and 30333. Tunnel account: silt-tunnel. Root SSH policy verified.'
