#!/bin/bash
# Compila OpenVPN per il telefono (arm64) e per provarlo su questo PC. Uso: android/vpn/openvpn.sh [cartella di lavoro]
# Escono android/strumenti/libopenvpn.so e <cartella>/linux/openvpn. OpenVPN resta un programma a parte, senza modifiche:
# si toglie solo libcap-ng, che serve con --user e sul telefono non esiste.
set -euo pipefail
Q=$(cd "$(dirname "$0")" && pwd); W=${1:-$HOME/.cache/plancia-ovpn}; mkdir -p "$W/giu"; cd "$W"
prendi() { [ -f "giu/$3" ] || curl -fsSL -o "giu/$3" "$2"; echo "$1  giu/$3" | sha256sum -c --quiet; }
prendi 0584613ade97a5ab67bf3e7b99feaaf6a70d50f8a2600a66cc32ed2458d64d63 https://github.com/OpenVPN/openvpn/releases/download/v2.7.10/openvpn-2.7.10.tar.gz openvpn-2.7.10.tar.gz
prendi 809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03 https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz openssl-3.5.10.tar.gz
prendi c0f892943208266f9b6543b3ae308fab6284c5c90e627931446fb49b4221a072 https://www.oberhumer.com/opensource/lzo/download/lzo-2.10.tar.gz lzo-2.10.tar.gz
prendi 537512904744b35e232912055ccf8ec66d768639ff3abe5788d90d792ec5f48b https://github.com/lz4/lz4/releases/download/v1.10.0/lz4-1.10.0.tar.gz lz4-1.10.0.tar.gz
# Compilatore di Google: dell'archivio (740 MB) serve solo la parte per arm64.
if [ ! -x ndk/bin/clang ]; then
  curl -fsSL -o giu/ndk.zip https://dl.google.com/android/repository/android-ndk-r30-linux.zip; echo "5107f898313790e449e87eee2183d9a20602dee9  giu/ndk.zip" | sha1sum -c --quiet
  python3 -I "$Q/ndk.py" giu/ndk.zip "$W/ndk"; rm giu/ndk.zip
fi
SSL="no-shared no-dso no-tests no-docs no-apps no-module no-engine no-legacy no-quic no-dtls no-ssl3 no-comp no-ui-console no-afalgeng no-async no-srp no-psk no-ct no-ocsp no-cms no-ts no-rc5 no-idea no-seed no-aria no-sm2 no-sm3 no-sm4 no-gost no-whirlpool"
fai() (
  O=$W/$1/fuori; rm -rf "${W:?}/$1"; mkdir -p "$O/dip"; cd "$W/$1"; for f in openssl-3.5.10 lzo-2.10 lz4-1.10.0 openvpn-2.7.10; do tar xzf "$W/giu/$f.tar.gz"; done
  if [ "$1" = android ]; then export ANDROID_NDK_ROOT=$W/ndk PATH=$W/ndk/bin:$PATH CC=aarch64-linux-android26-clang AR=llvm-ar RANLIB=llvm-ranlib NM=llvm-nm STRIP=llvm-strip; T="linux-aarch64 -DNO_SYSLOG"; H=aarch64-unknown-linux-gnu; else export CC=cc AR=ar STRIP=strip; T=linux-x86_64; H=x86_64-unknown-linux-gnu; fi
  F="-Os -ffunction-sections -fdata-sections -fstack-protector-strong -D_FORTIFY_SOURCE=2"
  (cd openssl-3.5.10; ./Configure $T $SSL $F --prefix=/ssl --openssldir=/nessuno --libdir=lib; make -j"$(nproc)" build_libs; make DESTDIR="$O" install_dev)
  (cd lzo-2.10; CFLAGS=$F ./configure --host=$H --disable-shared --enable-static --prefix="$O/dip"; make -j"$(nproc)"; make install)
  make -C lz4-1.10.0/lib -j"$(nproc)" liblz4.a CC="$CC" AR="$AR" CFLAGS="$F"; cp lz4-1.10.0/lib/liblz4.a "$O/dip/lib"; cp lz4-1.10.0/lib/lz4*.h "$O/dip/include"
  cd openvpn-2.7.10; I="-I$O/dip/include" L="-L$O/dip/lib"
  CFLAGS=$F OPENSSL_CFLAGS="-I$O/ssl/include" OPENSSL_LIBS="-L$O/ssl/lib -lssl -lcrypto" LZO_CFLAGS=$I LZO_LIBS="$L -llzo2" LZ4_CFLAGS=$I LZ4_LIBS="$L -llz4" LIBCAPNG_CFLAGS=" " LIBCAPNG_LIBS=" " \
    ./configure --host=$H --disable-dco --disable-plugins --disable-plugin-auth-pam --disable-plugin-down-root --disable-debug --disable-unit-tests --disable-ntlm --with-crypto-library=openssl LDFLAGS="-static -Wl,--gc-sections"
  sed -i '/^#define HAVE_LIBCAPNG 1/d' config.h; make -j"$(nproc)" -C src/compat; make -j"$(nproc)" -C src/openvpn openvpn LDFLAGS="-all-static -Wl,--gc-sections"; cp src/openvpn/openvpn ../openvpn; $STRIP ../openvpn
)
for x in linux android; do fai $x > "$W/$x.log" 2>&1 || { tail -30 "$W/$x.log"; exit 1; }; rm -rf "$W/$x"/*/ ; done
cp android/openvpn "$Q/../strumenti/libopenvpn.so"; ls -l "$Q/../strumenti/libopenvpn.so" linux/openvpn
