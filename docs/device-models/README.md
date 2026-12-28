# Device models

[Documentation](../README.md) · [Getting started](../guides/getting-started.md) · [Adapters](../guides/adapters.md) · [Troubleshooting](../guides/troubleshooting.md)

Every device package under [`device-models/examples/`](../../device-models/examples/)
has a README with its capabilities, addressing, example transactions,
limitations and generated register, command, state, fault and scenario tables.

| Package | Bus | Runtime driver | In the default configuration |
| --- | --- | --- | --- |
| [`atmel-at24c128`](../../device-models/examples/atmel-at24c128/README.md) | I2C | `at24c-eeprom` | yes |
| [`atmel-at24c256`](../../device-models/examples/atmel-at24c256/README.md) | I2C | `at24c-eeprom` | yes |
| [`bosch-bme280`](../../device-models/examples/bosch-bme280/README.md) | I2C | `generic-i2c-register` | yes |
| [`ethernet-icmp-host`](../../device-models/examples/ethernet-icmp-host/README.md) | Ethernet | `generic-ethernet-host` | yes |
| [`generic-gpio-bank-32`](../../device-models/examples/generic-gpio-bank/README.md) | GPIO | `generic-gpio-bank` | yes |
| [`generic-i2c-register`](../../device-models/examples/generic-i2c-register/README.md) | I2C | `generic-i2c-register` | yes |
| [`generic-spidev`](../../device-models/examples/generic-spidev/README.md) | SPI | `generic-spi-command` | yes |
| [`generic-uart-responder`](../../device-models/examples/generic-uart-responder/README.md) | UART | `generic-uart-responder` | yes |
| [`i2c-sensor-drdy`](../../device-models/examples/i2c-sensor-drdy/README.md) | I2C | `generic-i2c-register` | no |
| [`micron-mt25ql256aba8esf-0sit`](../../device-models/examples/micron-mt25ql256aba8esf-0sit/README.md) | SPI | `generic-spi-command` | yes |
| [`spi-sensor-drdy`](../../device-models/examples/spi-sensor-drdy/README.md) | SPI | `generic-spi-command` | no |

The default configuration is
[`config/vds-server.yaml`](../../config/vds-server.yaml); add a package path
under `device_packages` to load it.

## Writing and documenting a package

- [Device Package SDK](../development/device-package-sdk.md): layout, manifest
  and CLI.
- [Behavior-flow reference](device-behavior-flow-reference.md).
- [Scenario format](../development/scenario-format.md).

The package README starts from
[`tools/docs/templates/device-readme.md`](../../tools/docs/templates/device-readme.md).
The block between the `generated:device` markers is written from the package
YAML; edit the YAML, not the block:

```shell
python3 tools/docs/device_docs.py           # rewrite the generated blocks
python3 tools/docs/device_docs.py --check   # fail on drift
```

The generator needs PyYAML (`python3-yaml`).
