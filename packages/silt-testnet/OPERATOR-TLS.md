# Invitation toolbox TLS backport

Use `silt-sdk:v20-invite-tls` for the ARM64 operator toolbox. The December 1 build adds the Python Software Foundation's certificate distrust protection for CVE-2026-115557. The patch rejects verified chains containing any of eight compromised intermediate public keys, including cross-signatures under other roots. [Python advisory](https://github.com/psf/advisory-database/blob/main/advisories/python/PSF-2026-46.json) · [Official CPython 3.13 backport](https://github.com/python/cpython/commit/98f0e4ed349f370dc8a00366da1a9797e11c9ed5)

The overlay builds the two affected production files from Debian's exact `python3.13 3.13.5-2+deb13u5` source with the upstream CPython patch. The complete upstream SHA-256 distrust table is compiled into `_ssl`. Build dependencies are installed only in the builder. The final image inherits the invitation toolbox's Python interpreter, existing HTTP backport and operator executables. The shell-free network peer ships separately. Contributions from CPython are distributed under the included [Python license](patches/LICENSE-Python).

| Input or result | SHA-256 |
| --- | --- |
| Base operator image ID | `e9179319b8fbe8d25ae6e313806814993216b779331723f0487690d6a5589e76` |
| Reviewed overlay image ID | `13f7ebbe09ea2e2a3656adab34bf20e48eebb898d4c7579340c3e36d623682f9` |
| Debian source control file | `4be84e20fb902354fa86955e2fbea6e8bdbd158f54833423488308a9b3532662` |
| Debian packaging tarball | `a51f456e654ce2c9b40cc1db8005e5041cdb0b2c3aa96ab0871c49fe95280366` |
| Original Python source tarball | `93e583f243454e6e9e4588ca2c2662206ad961659863277afcdb96801647d640` |
| Two-file upstream patch | `95020962b5378a2fbcff1ce205e088d84794548f9c87e6a35d0db57b31912a19` |
| Operator's rebuilt `_ssl` module | `940cd3bd309c17fc0a9a31e66e4f073418678de45fbee07ae9bbcb54c9a4934a` |

From the source checkout, verify the input tag, build against the signed Debian snapshot dated `20261201T180000Z`, then check the result on loopback. The test generates a temporary local certificate and verifies TLS hostname and trust. It also checks that the complete 256 bytes of the upstream key table occur exactly once in the loaded extension.

```sh
test "$(docker image inspect --format '{{.Id}}' silt-sdk:v20-invite-rc)" = \
    sha256:e9179319b8fbe8d25ae6e313806814993216b779331723f0487690d6a5589e76 &&
docker build --platform linux/arm64 -t silt-sdk:v20-invite-tls \
    -f packages/silt-testnet/docker/OperatorTLS.Dockerfile packages/silt-testnet/patches
docker run --rm --network none --read-only --tmpfs /tmp:rw,nosuid,nodev \
    -v "$PWD/packages/silt-testnet/check_operator_tls.py:/check.py:ro" \
    -v "$PWD/packages/silt-testnet/patches/cpython-ssl-denylist.patch:/source.patch:ro" \
    silt-sdk:v20-invite-tls python3 -I /check.py --patch /source.patch
```

Debian's package database still reports the distributor version. Inventory tools based only on package versions will keep the corresponding advisory open. Tie this disposition to the verified module hash. When the system interpreter is upgraded, rebuild the toolbox with the distribution fix and repeat the TLS test.
