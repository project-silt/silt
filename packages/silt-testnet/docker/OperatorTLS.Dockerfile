# Use packages/silt-testnet/patches as the build context.
# The base manifest is the matched Linux ARM64 invitation operator image.
ARG SILT_OPERATOR=silt-sdk:v20-invite-rc
FROM ${SILT_OPERATOR} AS ssl-build
WORKDIR /build
COPY cpython-ssl-denylist.patch /build/
RUN set -eu; \
    module=/usr/lib/python3.13/lib-dynload/_ssl.cpython-313-aarch64-linux-gnu.so; \
    echo "850f11ced96de81b28b213587dddea46364f2caa73fc41cb744ce4228db1462b  $module" | sha256sum -c -; \
    echo '95020962b5378a2fbcff1ce205e088d84794548f9c87e6a35d0db57b31912a19  cpython-ssl-denylist.patch' | sha256sum -c -; \
    grep -q 'archive/debian/20261201T180000Z' /etc/apt/sources.list.d/debian.sources; \
    sed -i 's/^Types: deb$/Types: deb deb-src/' /etc/apt/sources.list.d/debian.sources; \
    apt-get -o Acquire::Check-Valid-Until=false update; \
    apt-get install -y --no-install-recommends gcc libc6-dev libbluetooth-dev dpkg-dev patch \
        python3.13-dev=3.13.5-2+deb13u5 libssl-dev=3.5.9-1~deb13u1; \
    apt-get -o Acquire::Check-Valid-Until=false source python3.13=3.13.5-2+deb13u5; \
    sha256sum *.dsc *.tar.*
WORKDIR /build/python3.13-3.13.5
RUN set -eu; \
    patch --batch --fuzz=0 -p1 < ../cpython-ssl-denylist.patch; \
    gcc -shared -fPIC -fno-strict-overflow -Wsign-compare -DNDEBUG -O2 \
        -fstack-protector-strong -D_FORTIFY_SOURCE=2 -DPy_BUILD_CORE_MODULE \
        -I/usr/include/python3.13 -IInclude/internal -IModules -IInclude \
        Modules/_ssl.c -Wl,-z,relro,-z,now -lssl -lcrypto -o /build/_ssl.so; \
    strip --strip-unneeded /build/_ssl.so

FROM ${SILT_OPERATOR}
LABEL org.opencontainers.image.description="Silt operator toolbox with the CPython 3.13 TLS certificate distrust backport"
COPY --from=ssl-build /build/_ssl.so /usr/lib/python3.13/lib-dynload/_ssl.cpython-313-aarch64-linux-gnu.so
RUN python3 -I -c "import ssl; assert ssl.create_default_context().cert_store_stats()['x509_ca'] > 0"
