#!/usr/bin/env bash
# Real Linux ABI end-to-end test of the bundled device models without a topology:
#
#   I2C       i2cdetect/i2cget/i2cset/i2ctransfer/i2cdump, BME280 and AT24C256 example apps
#   SPI       upstream spidev_test, MT25QL256 example app (identify, erase, program, read)
#   GPIO      gpiodetect/gpioinfo/gpioget/gpioset
#   UART      stty and the uart_ping example app on the PTY
#   Ethernet  ip/ping on a TAP interface inside a private network namespace
#
# Uses only device nodes it creates (/dev/i2c-91, /dev/spidev91.*, one gpio-sim chip).
# Needs the same privileges and modules as the signal scripts; see README.md.
set -u
E2E_NAME=devices
# shellcheck source=lib.sh
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"

BUS="${I2C_BUS:-91}"
SPI="${SPI_BUS:-91}"
API="http://127.0.0.1:$CONTROL_PORT/api/v1"
for node in "/dev/i2c-$BUS" "/dev/spidev$SPI.0" "/dev/spidev$SPI.1"; do
  [ ! -e "$node" ] || { echo "FAIL $node already exists; refusing to touch it"; exit 1; }
done

contains() { # <name> <text> <expected substring>
  if grep -qF -- "$3" <<< "$2"; then echo "PASS  $1"; else echo "FAIL  $1 (expected '$3' in:)"; echo "$2"; FAIL=1; fi
}

cat > "$WORK/server.yaml" <<YAML
schema_version: 1
server: { control_address: '127.0.0.1:$CONTROL_PORT' }
data_plane: { unix_socket: $SOCKET }
observability: { log_level: info }
event_store: { enabled: false }
device_packages:
$(for package in bosch-bme280 atmel-at24c256 generic-i2c-register generic-spidev \
  micron-mt25ql256aba8esf-0sit generic-gpio-bank generic-uart-responder ethernet-icmp-host; do
  echo "  - $REPO/device-models/examples/$package"
done)
YAML
"$BIN_SERVER" --config "$WORK/server.yaml" > "$WORK/server.log" 2>&1 &
PIDS+=($!)
wait_for 100 curl -sf "$API/health" > /dev/null || { echo "FAIL server"; cat "$WORK/server.log"; exit 1; }

adapter() { # <log name> <command...>
  local name=$1; shift
  "$@" > "$WORK/$name.out" 2> "$WORK/$name.err" &
  PIDS+=($!)
}
node() { wait_for 100 test -c "$1" || { echo "FAIL no $1"; cat "$WORK"/*.err; exit 1; }; }

echo; echo "=== I2C: distribution i2c-tools ==="
adapter i2c "$BIN_I2C_CUSE" --name "i2c-$BUS" --socket "$SOCKET" \
  --binding 0x76=bosch-bme280 --binding 0x50=atmel-at24c256 --binding 0x52=generic-i2c-register
node "/dev/i2c-$BUS"
MAP=$(i2cdetect -y "$BUS"); sed 's/^/    /' <<< "$MAP"
check "i2cdetect finds exactly the bound addresses" \
  "$(tail -n +2 <<< "$MAP" | cut -d: -f2 | grep -oE '[0-9a-f]{2}' | sort | paste -sd' ')" "50 52 76"
check "i2cget BME280 chip id" "$(i2cget -y "$BUS" 0x76 0xd0)" 0x60
check "i2cset exit status" "$(i2cset -y "$BUS" 0x52 0x01 0x7e b; echo $?)" 0
check "i2cget reads the written register" "$(i2cget -y "$BUS" 0x52 0x01 b)" 0x7e
check "i2cget word read" "$(i2cget -y "$BUS" 0x76 0x88 w)" 0x6b70
check "i2ctransfer combined burst" "$(i2ctransfer -y "$BUS" w1@0x76 0xf7 r8)" \
  "0x65 0x5a 0xc0 0x7e 0xed 0x00 0x75 0x30"
contains "i2cdump calibration row" "$(i2cdump -y -r 0x88-0x8f "$BUS" 0x76 b 2>&1)" "70 6b 43 67 18 fc 7d 8e"
if i2cget -y "$BUS" 0x33 0x00 > /dev/null 2>&1; then echo "FAIL  unbound address answered"; FAIL=1
else echo "PASS  unbound address is not acknowledged"; fi

echo; echo "=== I2C: unmodified BME280 application ==="
OUT=$(bme280_read "/dev/i2c-$BUS" 0x76 2>&1); STATUS=$?
sed 's/^/    /' <<< "$OUT"
check "bme280_read exit status" "$STATUS" 0
contains "temperature" "$OUT" "25.08 degC"
contains "pressure" "$OUT" "100653.25 Pa"
contains "humidity" "$OUT" "56.20 %RH"
curl -sf -X POST "$API/faults/bme280_transient_bus_error/enable"
OUT=$(bme280_read "/dev/i2c-$BUS" 0x76 2>&1); STATUS=$?
contains "injected bus error reaches the application" "$OUT" "attempt 1/3"
check "application recovers by retrying" "$STATUS" 0
curl -sf -X POST "$API/faults/bme280_transient_bus_error/disable"
curl -sf -X POST "$API/faults/bme280_wrong_chip_id/enable"
OUT=$(bme280_read "/dev/i2c-$BUS" 0x76 2>&1); STATUS=$?
contains "wrong part is detected" "$OUT" "unexpected chip id 0x58"
check "application fails on the wrong part" "$STATUS" 1
curl -sf -X POST "$API/faults/bme280_wrong_chip_id/disable"
curl -sf -X POST "$API/devices/bosch-bme280/reset" > /dev/null
check "chip id restored after reset" "$(i2cget -y "$BUS" 0x76 0xd0)" 0x60

echo; echo "=== I2C: AT24C256 application ==="
check "write exit status" "$(at24c256_tool -d "/dev/i2c-$BUS" write 0x0100 0xde 0xad 0xbe 0xef > /dev/null 2>&1; echo $?)" 0
contains "read back" "$(at24c256_tool -d "/dev/i2c-$BUS" read 0x0100 4 2>&1)" "0100: DE AD BE EF"

echo; echo "=== SPI: upstream spidev_test ==="
adapter spi0 "$BIN_SPI_CUSE" --name "spidev$SPI.0" --device-id generic-spidev --socket "$SOCKET"
adapter spi1 "$BIN_SPI_CUSE" --name "spidev$SPI.1" --device-id micron-mt25ql256aba8esf-0sit --socket "$SOCKET"
node "/dev/spidev$SPI.0"; node "/dev/spidev$SPI.1"
OUT=$("$SPIDEV_TEST" -D "/dev/spidev$SPI.0" -v -p '\xa2\x10\x20\x30' 2>&1); sed 's/^/    /' <<< "$OUT"
contains "spidev_test full duplex" "$OUT" "RX | A5 5A C3 3C"
contains "spidev_test JEDEC id" \
  "$("$SPIDEV_TEST" -D "/dev/spidev$SPI.1" -v -p '\x9f\x00\x00\x00' 2>&1)" "RX | 00 20 BA 19"

echo; echo "=== SPI: unmodified MT25QL256 application ==="
FLASH=(mt25ql256_tool -d "/dev/spidev$SPI.1")
contains "identify" "$("${FLASH[@]}" id 2>&1)" "JEDEC ID: 20 BA 19"
head -c 600 /dev/urandom > "$WORK/image.bin"
check "erase 4 KiB" "$("${FLASH[@]}" erase4k 0x10000 > "$WORK/erase.out" 2>&1; echo $?)" 0
check "program 600 bytes across pages" "$("${FLASH[@]}" write 0x10000 "$WORK/image.bin" > "$WORK/write.out" 2>&1; echo $?)" 0
"${FLASH[@]}" read 0x10000 600 2>/dev/null | grep -E '^[0-9a-f]{8}  ' | cut -c11-58 | tr -d ' \n' > "$WORK/read.hex"
od -An -v -tx1 "$WORK/image.bin" | tr -d ' \n' > "$WORK/image.hex"
check "read back matches" "$(cmp "$WORK/read.hex" "$WORK/image.hex" && echo same)" same

echo; echo "=== GPIO: libgpiod tools ==="
start_gpio_sim
gpiodetect | sed 's/^/    /'
contains "gpiodetect lists the chip" "$(gpiodetect)" "VDS4E E2E GPIO"
contains "gpioinfo lists 32 lines" "$(gpioinfo "$(basename "$CHIP")")" "32 lines"
registers() { curl -sf "$API/devices/generic-gpio-bank-32/registers"; }
BEFORE=$(registers)
gpioset --mode=time --sec=1 "$CHIP" 0=1 & SET=$!
sleep 0.5; AFTER=$(registers); wait "$SET"
if [ -n "$BEFORE" ] && [ "$BEFORE" != "$AFTER" ]; then echo "PASS  gpioset reaches the runtime registers"
else echo "FAIL  gpioset did not change the runtime: $AFTER"; FAIL=1; fi
check "gpioget output line" "$(gpioget "$CHIP" 16)" 0

echo; echo "=== UART: stty and uart_ping ==="
adapter uart vds4e-uart-pty --device-id generic-uart-responder --socket "$SOCKET"
wait_for 100 test -s "$WORK/uart.out"
PTY=$(grep -oE '/dev/pts/[0-9]+' "$WORK/uart.out" | head -1)
check "stty configures the PTY" "$(stty -F "$PTY" 115200 raw -echo; echo $?)" 0
check "stty reports the speed" "$(stty -F "$PTY" speed)" 115200
check "uart_ping" "$(timeout 5 uart_ping "$PTY" | tr -d '\r')" PONG

echo; echo "=== Ethernet: ip and ping in a private network namespace ==="
OUT=$(VDS_SOCKET="$SOCKET" unshare --net bash -c '
  vds4e-ethernet-tap --device-id ethernet-icmp-host --socket "$VDS_SOCKET" --ifname vds91 > /dev/null & TAP=$!
  for _ in $(seq 50); do ip link show vds91 > /dev/null 2>&1 && break; sleep 0.1; done
  ip address add 192.0.2.1/24 dev vds91 && ip link set vds91 up
  ping -I vds91 -c 3 -i 0.2 -W 2 192.0.2.2; echo "neighbour: $(ip neigh show dev vds91)"
  kill $TAP' 2>&1)
sed 's/^/    /' <<< "$OUT"
contains "ping" "$OUT" "3 packets transmitted, 3 received, 0% packet loss"

echo; grep -Ei '"level":"ERROR"|panic' "$WORK/server.log" | head -5
echo "### RESULT $E2E_NAME: $([ "$FAIL" = 0 ] && echo ALL_PASS || echo FAILURES)"
exit "$FAIL"
