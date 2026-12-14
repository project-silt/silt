#!/bin/sh
# Test for W7 N1-4: verify-openssl.sh passes on the real tree and FAILS on each tampering.
# Works on a temporary copy; the checkout is never modified. Run from the repository root.
set -u
ROOT=$(pwd); TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
fresh() { rm -rf "$TMP/r"; mkdir -p "$TMP/r/vendor" "$TMP/r/silt"
  cp -R "$ROOT/vendor/openssl-src" "$TMP/r/vendor/"; cp -R "$ROOT/silt/openssl" "$TMP/r/silt/"; }
run() { (cd "$TMP/r" && sh silt/openssl/verify-openssl.sh > "$TMP/out" 2>&1); }
bad=0
expect() { # expect pass|fail NAME
  if run; then got=pass; else got=fail; fi
  if [ "$got" = "$1" ]; then echo "ok   $2 ($got$( [ $got = fail ] && echo ": $(grep FAIL "$TMP/out")"))"
  else echo "BAD  $2: expected $1, got $got"; tail -3 "$TMP/out"; bad=1; fi
}
fresh; expect pass "untouched tree"
fresh; echo "// x" >> "$TMP/r/vendor/openssl-src/src/lib.rs"; expect fail "lib.rs changed"
fresh; sed -i.b 's/no-dtls/no-xxxx/' "$TMP/r/vendor/openssl-src/src/lib.rs"; rm -f "$TMP/r/vendor/openssl-src/src/lib.rs.b"; expect fail "build option changed"
fresh; touch "$TMP/r/vendor/openssl-src/src/extra.rs"; expect fail "extra file"
fresh; printf x >> "$TMP/r/vendor/openssl-src/openssl-3.5.10.tar.gz"; expect fail "tarball changed"
fresh; python3 -c "
import sys; p=sys.argv[1]; L=open(p).read().split('\n'); i=len(L)//2
L[i]=('A' if L[i][5]!='A' else 'B').join([L[i][:5], L[i][6:]]); open(p,'w').write('\n'.join(L))" \
  "$TMP/r/vendor/openssl-src/openssl-3.5.10.tar.gz.asc"; expect fail "signature body changed"
fresh; echo x >> "$TMP/r/vendor/openssl-src/README.md"; expect fail "README changed"
exit $bad
