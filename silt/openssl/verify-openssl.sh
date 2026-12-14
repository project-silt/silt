#!/bin/sh
# Prove that vendor/openssl-src is the official OpenSSL release plus a small, recorded change.
# Run from the repository root (needs Docker and network):
#     sh silt/openssl/verify-openssl.sh                 # verify; exit 1 on ANY difference
#     sh silt/openssl/verify-openssl.sh --write-patch   # (maintainer) record silt/openssl/openssl-src.patch
#
# Checks, each fatal:
#  1. vendor/openssl-src/openssl-$VERSION.tar.gz has the pinned SHA-256, which is also the
#     constant the build checks (SILT_TARBALL_SHA256 in vendor/openssl-src/src/lib.rs).
#  2. Its committed signature (.asc) is a GOOD and VALID signature by OpenSSL's release key
#     (primary fingerprint pinned below), and the committed tarball is byte-identical to the
#     one OpenSSL publishes.
#  3. The crate files are the published openssl-src $BASE_CRATE (checksum pinned) plus exactly
#     the recorded patch silt/openssl/openssl-src.patch; no other file is present.
set -eu
VERSION=3.5.10
SHA256=809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
# OpenSSL release key (openssl-library.org/source): B146 647E 45A7 B339 47AB 226B 2A2C 87D1 6169 2D40
KEY=B146647E45A7B33947AB226B2A2C87D161692D40
BASE_CRATE=300.5.5+3.5.5
BASE_SHA256=3f1787d533e03597a7934fd0a765f0d28e94ecc5fb7789f8053b1e699a56f709
ALPINE=alpine@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab
ROOT=$(pwd)
[ -f "$ROOT/vendor/openssl-src/src/lib.rs" ] || { echo "run from the repository root"; exit 2; }
MODE=verify; [ "${1:-}" = "--write-patch" ] && MODE=write
docker run --rm -v "$ROOT/vendor/openssl-src:/vendored:ro" -v "$ROOT/silt/openssl:/rec" \
  -e VERSION=$VERSION -e SHA256=$SHA256 -e KEY=$KEY -e BASE_CRATE=$BASE_CRATE \
  -e BASE_SHA256=$BASE_SHA256 -e MODE=$MODE "$ALPINE" sh -euc '
fail() { echo "FAIL: $*"; exit 1; }
apk add -q gnupg gnupg-keyboxd curl diffutils >/dev/null || fail "apk"
cd /tmp
T=/vendored/openssl-$VERSION.tar.gz
echo "$SHA256  $T" | sha256sum -c - >/dev/null || fail "committed tarball SHA-256 is not $SHA256"
grep -q "\"$SHA256\"" /vendored/src/lib.rs || fail "build constant SILT_TARBALL_SHA256 differs"
echo "1. tarball SHA-256 $SHA256 (also the build check)"
gpg --batch -q --keyserver hkps://keys.openpgp.org --recv-keys $KEY || fail "fetching key $KEY"
gpg --batch --status-fd 1 --verify $T.asc $T > status 2>/dev/null || fail "signature does not verify"
grep -q "^\[GNUPG:\] GOODSIG " status || fail "no GOODSIG"
grep -Eq "^\[GNUPG:\] VALIDSIG .* $KEY\$" status || fail "not signed by the OpenSSL release key $KEY"
curl -fsSL -o upstream.tar.gz https://github.com/openssl/openssl/releases/download/openssl-$VERSION/openssl-$VERSION.tar.gz || fail "download"
cmp -s upstream.tar.gz $T || fail "committed tarball differs from the published one"
echo "2. signature GOOD and VALID by $KEY; identical to the published tarball"
curl -fsSL -o base.crate https://static.crates.io/crates/openssl-src/openssl-src-$BASE_CRATE.crate || fail "crate download"
echo "$BASE_SHA256  base.crate" | sha256sum -c - >/dev/null || fail "base crate checksum"
tar xzf base.crate; B=openssl-src-$BASE_CRATE
: > patch
for f in Cargo.toml Cargo.toml.orig src/lib.rs; do
  diff -u --label a/$f --label b/$f $B/$f /vendored/$f >> patch || [ $? -eq 1 ] || fail "diff $f"
done
if [ "$MODE" = write ]; then cp patch /rec/openssl-src.patch; echo "wrote silt/openssl/openssl-src.patch"; exit 0; fi
cmp -s patch /rec/openssl-src.patch || { diff -u /rec/openssl-src.patch patch | head -40; fail "build files differ from the recorded patch"; }
for f in LICENSE-APACHE LICENSE-MIT README.md; do cmp -s $B/$f /vendored/$f || fail "$f differs from the base crate"; done
EXPECT="Cargo.toml Cargo.toml.orig LICENSE-APACHE LICENSE-MIT README.md openssl-$VERSION.tar.gz openssl-$VERSION.tar.gz.asc src/lib.rs .gitignore"
for f in $(cd /vendored && find . -type f ! -path "./openssl/*" | sed "s|^\./||"); do
  case " $EXPECT " in *" $f "*) ;; *) fail "unexpected file vendor/openssl-src/$f";; esac
done
echo "3. crate = openssl-src $BASE_CRATE + silt/openssl/openssl-src.patch ($(grep -c "^[+-][^+-]" patch) changed lines), no other files"
echo OK
'
