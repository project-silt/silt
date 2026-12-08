#!/bin/sh
# Port 443 arrives through the existing public relay and the ALPN router.
set -eu
umask 077
domain=rpc.siltnetwork.org
mode=${1:?specify staging, once or renewer}
case "$mode" in
  staging) ca=https://acme-staging-v02.api.letsencrypt.org/directory ;;
  once|renewer) ca=https://acme-v02.api.letsencrypt.org/directory ;;
  *) exit 2 ;;
esac
test "${SILT_LE_ACCEPTED:-}" = yes || { echo "Let's Encrypt agreement acceptance is required." >&2; exit 1; }

exec 9>/acme/manager.lock
flock -n 9 || { echo "Another Silt certificate manager is active." >&2; exit 1; }
socket=/acme/challenge.sock
if test -S "$socket"; then rm "$socket"; fi
if test -e "$socket"; then echo "Unexpected object at challenge socket path." >&2; exit 1; fi
socat UNIX-LISTEN:"$socket",mode=0660,fork TCP4:127.0.0.1:10443 &
bridge=$!
trap 'kill "$bridge" 2>/dev/null || :; wait "$bridge" 2>/dev/null || :; rm -f "$socket"' EXIT
trap 'exit 0' HUP TERM INT

issue_or_check() {
  # Lego run checks ACME renewal information and remaining validity when a
  # certificate exists. Its first invocation orders a certificate.
  /lego run --path /state --domains "$domain" --account-id silt-rpc \
    --server "$ca" --accept-tos --key-type EC384 \
    --tls --tls.address 127.0.0.1:10443 --cert.timeout 180 --http-timeout 45 "$@" || return 1
  base="/state/certificates/$domain"
  if test "$mode" = staging; then
    openssl x509 -in "$base.crt" -noout -subject -issuer -dates || return 1
    return 0
  fi
  # Check the chain, host and key pair before making the bundle visible.
  openssl verify -purpose sslserver -verify_hostname "$domain" \
    -CAfile /etc/ssl/certs/ca-certificates.crt -untrusted "$base.crt" "$base.crt" || return 1
  openssl x509 -in "$base.crt" -noout -pubkey > /tmp/cert-public.pem || return 1
  openssl pkey -in "$base.key" -pubout > /tmp/key-public.pem || return 1
  cmp -s /tmp/cert-public.pem /tmp/key-public.pem || { echo "TLS key mismatch" >&2; return 1; }
  new=$(mktemp /tls/.identity.XXXXXXXX) || return 1
  if ! cat "$base.crt" "$base.key" > "$new"; then rm -f "$new"; return 1; fi
  if test -f /tls/identity.pem && cmp -s "$new" /tls/identity.pem; then
    rm -f "$new"
  else
    mv -f "$new" /tls/identity.pem || { rm -f "$new"; return 1; }
    echo "Issued TLS bundle is ready for the gateway."
  fi
  openssl x509 -in "$base.crt" -noout -dates -issuer || return 1
}

if test "$mode" != renewer; then
    issue_or_check --no-random-sleep
    exit $?
fi
while kill -0 "$bridge"; do
    delay=43200
    if ! issue_or_check; then echo "Certificate check failed. Retrying in one hour." >&2; delay=3600; fi
    sleep "$delay" &
    wait "$!"
done
exit 1
