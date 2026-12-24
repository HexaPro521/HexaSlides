#!/bin/bash
# Usage: packaging/linux32.sh i686|armv7 TARGET_DIR. Run on Debian 12 (amd64), as root.
# Builds the 32-bit Linux program. There is no ready-made Skia for these, so this
# compiles it too, which takes a while the first time.
# Set SETUP=1 to install what is needed first.
set -eu
case $1 in
  i686) run=; target=i686-unknown-linux-gnu; gnu=i686-linux-gnu; deb=i386; lib=i386-linux-gnu; clang="--target=i686-linux-gnu -msse2 -mfpmath=sse" ;;
  armv7) run=qemu-arm-static; target=armv7-unknown-linux-gnueabihf; gnu=arm-linux-gnueabihf; deb=armhf; lib=arm-linux-gnueabihf; clang="--target=armv7-linux-gnueabihf -mfpu=neon -mfloat-abi=hard" ;;
  *) echo "i686 or armv7?"; exit 1 ;;
esac
if [ "${SETUP:-}" ]; then
  export DEBIAN_FRONTEND=noninteractive
  dpkg --add-architecture $deb
  apt-get update -q
  apt-get install -qy --no-install-recommends ca-certificates curl git python3 ninja-build pkg-config file \
    clang-19 libclang-19-dev g++ g++-$gnu libc6-dev:$deb libfontconfig-dev:$deb libfreetype-dev:$deb qemu-user-static
  if ! command -v cargo > /dev/null; then
    curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal
    . "$HOME/.cargo/env"
  fi
  rustup target add $target
fi
T=${target//-/_}
export CC_$T="clang-19" CXX_$T="clang++-19" CFLAGS_$T="$clang" CXXFLAGS_$T="$clang"
# Skia's build reads these two.
export CC=clang-19 CXX=clang++-19
export CARGO_TARGET_$(echo $T | tr a-z A-Z)_LINKER=$gnu-gcc
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=/usr/lib/$lib/pkgconfig:/usr/share/pkgconfig
export BINDGEN_EXTRA_CLANG_ARGS="$clang"
cargo build --release --locked --target $target --target-dir "$2" ${CARGO_ARGS:-}
exe=$2/$target/release/hexaslides
file "$exe"
# Check that it runs. The sample has six slides, one of them hidden.
out=$(mktemp -d)
$run "$exe" --convert tests/sample.pptx "$out/again.pptx"
$run "$exe" --convert tests/sample.pptx "$out/pictures"
test "$(ls "$out"/pictures/*.png | wc -l)" = 5
