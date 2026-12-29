import time
import bme280
from smbus2 import SMBus

BUS = 3          # /dev/i2c-3
ADDR = 0x50

with SMBus(BUS) as bus:
    chip_id = bus.read_byte_data(ADDR, 0xD0)
    print(f"Chip ID: 0x{chip_id:02X}")

    if chip_id != 0x60:
        raise RuntimeError("BME280 not detected")

    calibration = bme280.load_calibration_params(bus, ADDR)

    while True:
        data = bme280.sample(bus, ADDR, calibration)

        print(f"T: {data.temperature:.2f} °C | "
              f"H: {data.humidity:.2f} % | "
              f"P: {data.pressure:.2f} hPa")

        time.sleep(1)
