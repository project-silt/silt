#!/bin/sh
# Prove that vendor/openssl-src is the official OpenSSL release plus a small, listed change.
# Run from the repository root:  sh silt/openssl/verify-openssl.sh      (needs Docker and network)
#   --fetch   first fill vendor/openssl-src/openssl from the verified tarball (the 139 MB tree
#             is not committed; it is ignored by git and rebuilt from the signed release).
#
# 1. Downloads openssl-$VERSION.tar.gz and its .asc from OpenSSL's GitHub release.
# 2. Verifies the signature with OpenSSL's release key (primary fingerprint pinned below) and
#    the SHA-256 pinned below.
# 3. Checks that vendor/openssl-src/openssl is byte-for-byte the tarball's tree (diff -r).
# 4. Downloads openssl-src $BASE_CRATE from crates.io (checksum pinned) and prints the diff of
#    its build files against vendor/openssl-src: only the version and the Silt build options.
set -eu
VERSION=3.5.10
SHA256=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
# OpenSSL release key (openssl-library.org/source): B146 647E 45A7 B339 47AB 226B 2A2C 87D1 6169 2D40
KEY=B146647E45A7B33947AB226B2A2C87D161692D40
BASE_CRATE=300.5.5+3.5.5
BASE_SHA256=3f1787d533e03597a7934fd0a765f0d28e94ecc5fb7789f8053b1e699a56f709
ROOT=$(pwd)
[ -f "$ROOT/vendor/openssl-src/src/lib.rs" ] || { echo "run from the repository root"; exit 2; }
FETCH=0; [ "${1:-}" = "--fetch" ] && FETCH=1
MODE=ro; [ $FETCH = 1 ] && MODE=rw
docker run --rm -v "$ROOT/vendor/openssl-src:/vendored:$MODE" -e FETCH=$FETCH \
  -e VERSION=$VERSION -e SHA256=$SHA256 -e KEY=$KEY -e BASE_CRATE=$BASE_CRATE -e BASE_SHA256=$BASE_SHA256 \
  alpine:3 sh -euc '
apk add -q gnupg gnupg-keyboxd curl diffutils >/dev/null
cd /tmp
base=https://github.com/openssl/openssl/releases/download/openssl-$VERSION
curl -fsSLO $base/openssl-$VERSION.tar.gz
curl -fsSLO $base/openssl-$VERSION.tar.gz.asc
echo "$SHA256  openssl-$VERSION.tar.gz" | sha256sum -c -
gpg --batch -q --keyserver hkps://keys.openpgp.org --recv-keys $KEY
gpg --batch --status-fd 1 --verify openssl-$VERSION.tar.gz.asc openssl-$VERSION.tar.gz 2>/dev/null \
  | grep -E "^\[GNUPG:\] VALIDSIG .* $KEY\$" >/dev/null || { echo "SIGNATURE CHECK FAILED"; exit 1; }
echo "signature: good, by the OpenSSL release key $KEY"
tar xzf openssl-$VERSION.tar.gz
if [ "$FETCH" = 1 ]; then rm -rf /vendored/openssl; cp -a openssl-$VERSION /vendored/openssl; echo "fetched into vendor/openssl-src/openssl"; fi
diff -r openssl-$VERSION /vendored/openssl && echo "tree: vendor/openssl-src/openssl == openssl-$VERSION.tar.gz"
curl -fsSL -o base.crate https://static.crates.io/crates/openssl-src/openssl-src-$BASE_CRATE.crate
echo "$BASE_SHA256  base.crate" | sha256sum -c -
tar xzf base.crate
echo "--- Silt changes to openssl-src $BASE_CRATE (build files only):"
for f in Cargo.toml Cargo.toml.orig src/lib.rs; do diff -u openssl-src-$BASE_CRATE/$f /vendored/$f || true; done
for f in LICENSE-APACHE LICENSE-MIT README.md; do cmp openssl-src-$BASE_CRATE/$f /vendored/$f; done
echo "OK"
'
