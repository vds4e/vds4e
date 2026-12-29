#!/usr/bin/env bash
# Builds everything the signal E2E scripts execute into $WORK/bin:
# vds-server, the host adapters, the example applications and the upstream spidev_test.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
WORK="${WORK:?set WORK to the build directory}"
LINUX_URL="https://raw.githubusercontent.com/torvalds/linux/v6.8"
mkdir -p "$WORK/bin"

cargo build --release --locked -p vds-server --manifest-path "$REPO/Cargo.toml"
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps --manifest-path "$REPO/Cargo.toml" \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
cp "$TARGET_DIR/release/vds-server" "$WORK/bin/"

for adapter in spi-cuse i2c-cuse gpio-sim uart-pty ethernet-tap; do
  cmake -S "$REPO/adapters/$adapter" -B "$WORK/build-$adapter" -DCMAKE_BUILD_TYPE=Release > /dev/null
  cmake --build "$WORK/build-$adapter" --parallel > /dev/null
  cp "$WORK/build-$adapter/vds4e-$adapter" "$WORK/bin/"
done

if [ -z "${SKIP_SPIDEV_TEST:-}" ]; then  # needs network access once
  # The tool and the kernel headers must match: older distributions lack newer SPI flags.
  mkdir -p "$WORK/uapi/linux/spi"
  fetch() { [ -s "$2" ] || { curl -fsSL -o "$2.part" "$LINUX_URL/$1" && mv "$2.part" "$2"; }; }
  fetch tools/spi/spidev_test.c "$WORK/spidev_test.c"
  fetch include/uapi/linux/spi/spi.h "$WORK/uapi/linux/spi/spi.h"
  fetch include/uapi/linux/spi/spidev.h "$WORK/uapi/linux/spi/spidev.h"
  gcc -O2 -isystem "$WORK/uapi" -o "$WORK/bin/spidev_test" "$WORK/spidev_test.c"
fi
for example in bosch-bme280-embedded/bme280_read atmel-at24c256-embedded/at24c256_tool \
  micron-mt25ql256-embedded/mt25ql256_tool generic-uart-embedded/uart_ping; do
  gcc -O2 -std=c11 -D_DEFAULT_SOURCE -o "$WORK/bin/$(basename "$example")" "$REPO/examples/$example.c"
done
echo "binaries in $WORK/bin"
