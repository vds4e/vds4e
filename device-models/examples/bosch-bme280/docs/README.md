# BME280 model

## Source

Bosch Sensortec, *BME280 - Data sheet*, document revision 1.24, February 2024,
document number BST-BME280-DS001-24, distributed by bosch-sensortec.com as
`bst-bme280-ds002.pdf` (page footers of the same file still read
DS001-23, revision 1.23).

| Model content | Datasheet reference |
| --- | --- |
| Sensor modes and mode changes | Sections 3.3.1 to 3.3.4, Figure 3 |
| Trimming register layout and data types | Section 4.2.2, Table 16 |
| Integer compensation formulas | Section 4.2.3 |
| Register addresses and reset values | Section 5.3, Table 18 |
| Chip id, reset, `ctrl_hum` | Sections 5.4.1 to 5.4.3, Tables 19 and 20 |
| `status`, `ctrl_meas`, `config` | Sections 5.4.4 to 5.4.6, Tables 21 to 28 |
| Data registers | Sections 5.4.7 to 5.4.9, Tables 29 to 31 |
| I2C address and transfers | Section 6.2 |
| Conversion time | Section 9.1 (appendix B) |

## Attaching

The 7-bit address is `0x76` with SDO to GND and `0x77` with SDO to VDDIO.

```shell
i2cget -y 0 0x76 0xd0              # 0x60
i2ctransfer -y 0 w1@0x76 0xf7 r8
```

## Fixture

The values below are **test fixtures**, not data from a real chip. Calibration
words are individual factory data on real hardware.

- Temperature and pressure trimming values and raw samples are the sample
  values published in the *BMP280* data sheet (BST-BMP280-DS001-26, revision
  1.26, section 3.12). The BMP280 shares this register layout and these
  temperature and pressure formulas.
- Humidity trimming values and the raw humidity sample are synthetic.

| Parameter | Value | Parameter | Value |
| --- | ---: | --- | ---: |
| `dig_T1` | 27504 | `dig_P7` | 15500 |
| `dig_T2` | 26435 | `dig_P8` | -14600 |
| `dig_T3` | -1000 | `dig_P9` | 6000 |
| `dig_P1` | 36477 | `dig_H1` | 75 |
| `dig_P2` | -10685 | `dig_H2` | 370 |
| `dig_P3` | 3024 | `dig_H3` | 0 |
| `dig_P4` | 2855 | `dig_H4` | 313 |
| `dig_P5` | 140 | `dig_H5` | 50 |
| `dig_P6` | -7 | `dig_H6` | 30 |

Raw data at `0xF7..0xFE` is `65 5A C0 7E ED 00 75 30`: pressure 415148,
temperature 519888, humidity 30000.

**Deviation from the datasheet:** after power-on the real device reads
`0x80000` for pressure and temperature and `0x8000` for humidity until a
measurement has run. This model computes no samples, so the data registers hold
the sample from reset onwards, including in sleep mode and after a device reset.

## Forced mode

Writing `ctrl_meas` with mode `01` or `10` starts one measurement:

1. `status.measuring` (bit 3 of `0xF3`) reads 1.
2. After 9.3 ms it reads 0 and the mode bits of `ctrl_meas` read `00`. The
   oversampling bits keep their values.
3. The next measurement needs another write to `ctrl_meas`.

```shell
i2cset -y 0 0x76 0xf4 0x25         # x1 oversampling, forced mode
i2cget -y 0 0x76 0xf4              # 0x24 once the measurement has ended
```

| Behavior | Source |
| --- | --- |
| Modes `01` and `10` are both forced mode | Table 25 |
| One measurement, then sleep mode | Section 3.3.3 |
| Meaning of `measuring` | Table 21 |
| A mode written during a measurement takes effect when it ends | Section 3.3.1 |
| 9.3 ms | Section 9.1, maximum time with x1 oversampling for all three: 1.25 + 2.3 + (2.3 + 0.575) + (2.3 + 0.575) |

Simplifications:

- The conversion time is **always 9.3 ms**. On the real device it depends on the
  oversampling settings; the same formula gives 112.8 ms for x16 on all three.
  An application that waits too briefly for its settings passes here and fails on
  hardware.
- The data registers do not change; every measurement returns the fixture.
- During a measurement, `ctrl_meas` reads back the new value at once. Only the
  last mode written counts when the measurement ends: normal mode is entered,
  any other value leads to sleep. Forced mode written during a measurement does
  not start another one.

Scenarios: [`07-forced-mode.yaml`](../scenarios/07-forced-mode.yaml) polls
`status` through two measurements and
[`08-mode-changes.yaml`](../scenarios/08-mode-changes.yaml) covers every mode
change.

## Using your own behavior flow

[`flows/behavior.yaml`](../flows/behavior.yaml) implements the three modes. A
device runs one flow, so a flow applied in the editor **replaces** it. This also
holds for a flow that was applied before the package had one: the server stores it
and runs it again after an upgrade.

With a flow that does not use the `measure` event, for example one that only
cycles the temperature, writes to `ctrl_meas` are stored, `status.measuring` stays
0 and the mode does not return to sleep. Applications that wait for
`measuring` to clear still work.

To have both, export the packaged flow and add your register changes to its
states. A separate temperature cycle cannot run beside it, because a device is in
one state at a time. **Restore packaged** brings forced mode back.

## Expected compensated values

Computed with a standalone script implementing the integer formulas of section
4.2.3, separately from the C example:

| Quantity | Raw result | Value |
| --- | --- | --- |
| `t_fine` | 128422 | |
| Temperature | 2508 (0.01 degC) | 25.08 degC |
| Pressure | 25767233 (Q24.8 Pa) | 100653.25 Pa |
| Humidity | 57552 (Q22.10 %RH) | 56.20 %RH |

The double precision formulas of appendix 8.1 give 25.0825 degC, 100653.27 Pa
and 56.206 %RH. The BMP280 sample sheet lists 25.08 degC and 100653.27 Pa.

## Faults

All are disabled by default.

| Fault | Effect | Scenario error code |
| --- | --- | --- |
| `bme280_transient_bus_error` | The first chip id read after enabling fails. | `fault_return_error` |
| `bme280_wrong_chip_id` | `chip_id` reads `0x58`, until a device reset. | none |
| `bme280_corrupt_temperature_byte` | `temp_msb` is returned XOR `0x01`. | none |

A stuck value persists after the fault is disabled, until the device is reset.

## Unsupported behaviour

Apart from the sensor modes, the model stores bytes and does not behave like the
sensor's internal logic.

- **Soft reset:** writing `0xB6` to `0xE0` is accepted and does nothing.
- **Reset register read:** the real register reads `0x00`; here it is
  write-only and reading it fails the transfer.
- **Multi-byte writes:** the real device takes register address and data
  *pairs* (section 6.2.1) without auto-increment. The model auto-increments, so
  write one register per I2C message.
- **Normal mode:** the mode is stored, but no measurement cycle runs and
  `status.measuring` stays 0.
- `status.im_update` is never set and there is no start-up time.
- `ctrl_hum` takes effect immediately; the latch on a `ctrl_meas` write is not
  modelled. Writes to `config` in normal mode are never ignored.
- Oversampling, skipped measurements, IIR filter, standby timing, data
  resolution and noise do not change the data registers.
- Data register shadowing is not modelled.
- SPI mode, the 3-wire option and electrical behaviour are not modelled.
- Reserved addresses read `0x00` and store writes. Writing a read-only register
  fails the transfer; the datasheet does not specify a bus error for this.
