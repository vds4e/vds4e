/*
 * Read one temperature, pressure and humidity sample from a BME280 through
 * Linux i2c-dev. Compensation follows the fixed-point formulas of the Bosch
 * BME280 data sheet, section 4.2.3.
 */
#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <fcntl.h>
#include <linux/i2c-dev.h>
#include <linux/i2c.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <time.h>
#include <unistd.h>

#define REG_CALIB_TP  0x88
#define REG_CALIB_H1  0xA1
#define REG_ID        0xD0
#define REG_CALIB_H   0xE1
#define REG_CTRL_HUM  0xF2
#define REG_STATUS    0xF3
#define REG_CTRL_MEAS 0xF4
#define REG_CONFIG    0xF5
#define REG_DATA      0xF7

#define CHIP_ID          0x60
#define STATUS_MEASURING 0x08u
#define STATUS_IM_UPDATE 0x01u
/* osrs_t x1, osrs_p x1, forced mode. */
#define CTRL_MEAS_FORCED_X1 0x25
#define CTRL_HUM_X1         0x01
/* Maximum measurement time at x1/x1/x1 is 9.3 ms (data sheet appendix B). */
#define MEASURE_DELAY_MS  10
#define STATUS_POLLS      20
#define TRANSFER_ATTEMPTS 3

struct bus {
	int fd;
	uint16_t address;
};

struct calibration {
	uint16_t t1, p1;
	int16_t t2, t3, p2, p3, p4, p5, p6, p7, p8, p9, h2, h4, h5;
	uint8_t h1, h3;
	int8_t h6;
};

struct sample {
	int32_t temperature; /* 0.01 degC */
	uint32_t pressure;   /* Pa, Q24.8 */
	uint32_t humidity;   /* %RH, Q22.10 */
};

static void sleep_ms(long milliseconds) {
	const struct timespec delay = { .tv_sec = 0, .tv_nsec = milliseconds * 1000000L };
	(void) nanosleep(&delay, NULL);
}

static bool is_transient(int error) {
	return error == EIO || error == ENXIO || error == EREMOTEIO || error == EAGAIN || error == ETIMEDOUT;
}

/* Run one combined transfer, retrying bus errors a bounded number of times. */
static int transfer(const struct bus *bus, struct i2c_msg *messages, unsigned int count) {
	struct i2c_rdwr_ioctl_data data = { .msgs = messages, .nmsgs = count };
	int error = EIO;
	for (int attempt = 1; attempt <= TRANSFER_ATTEMPTS; ++attempt) {
		const int result = ioctl(bus->fd, I2C_RDWR, &data);
		if (result == (int) count) return 0;
		error = result < 0 ? errno : EIO;
		if (!is_transient(error)) break;
		fprintf(stderr, "I2C transfer failed (attempt %d/%d): %s\n", attempt, TRANSFER_ATTEMPTS, strerror(error));
		if (attempt < TRANSFER_ATTEMPTS) sleep_ms(2);
	}
	return -error;
}

static int read_registers(const struct bus *bus, uint8_t reg, uint8_t *data, uint16_t length) {
	struct i2c_msg messages[2] = {
		{ .addr = bus->address, .flags = 0, .len = 1, .buf = &reg },
		{ .addr = bus->address, .flags = I2C_M_RD, .len = length, .buf = data },
	};
	return transfer(bus, messages, 2);
}

static int write_register(const struct bus *bus, uint8_t reg, uint8_t value) {
	uint8_t request[2] = { reg, value };
	struct i2c_msg message = { .addr = bus->address, .flags = 0, .len = 2, .buf = request };
	return transfer(bus, &message, 1);
}

static int wait_status_clear(const struct bus *bus, uint8_t mask) {
	for (int poll = 0; poll < STATUS_POLLS; ++poll) {
		uint8_t status = 0;
		const int result = read_registers(bus, REG_STATUS, &status, 1);
		if (result < 0) return result;
		if ((status & mask) == 0) return 0;
		sleep_ms(1);
	}
	return -ETIMEDOUT;
}

static uint16_t le16(const uint8_t *bytes) {
	return (uint16_t) (bytes[0] | (bytes[1] << 8));
}

static int read_calibration(const struct bus *bus, struct calibration *cal) {
	uint8_t tp[24], h[7];
	int result = read_registers(bus, REG_CALIB_TP, tp, sizeof(tp));
	if (result == 0) result = read_registers(bus, REG_CALIB_H1, &cal->h1, 1);
	if (result == 0) result = read_registers(bus, REG_CALIB_H, h, sizeof(h));
	if (result < 0) return result;

	cal->t1 = le16(tp);
	cal->t2 = (int16_t) le16(tp + 2);
	cal->t3 = (int16_t) le16(tp + 4);
	cal->p1 = le16(tp + 6);
	cal->p2 = (int16_t) le16(tp + 8);
	cal->p3 = (int16_t) le16(tp + 10);
	cal->p4 = (int16_t) le16(tp + 12);
	cal->p5 = (int16_t) le16(tp + 14);
	cal->p6 = (int16_t) le16(tp + 16);
	cal->p7 = (int16_t) le16(tp + 18);
	cal->p8 = (int16_t) le16(tp + 20);
	cal->p9 = (int16_t) le16(tp + 22);
	cal->h2 = (int16_t) le16(h);
	cal->h3 = h[2];
	/* H4 and H5 are signed 12-bit values sharing the byte at 0xE5. */
	cal->h4 = (int16_t) ((int8_t) h[3] * 16 + (h[4] & 0x0F));
	cal->h5 = (int16_t) ((int8_t) h[5] * 16 + (h[4] >> 4));
	cal->h6 = (int8_t) h[6];
	return 0;
}

/* Returns false when the trimming values would cause a division by zero. */
static bool compensate(const struct calibration *cal, int32_t adc_t, int32_t adc_p, int32_t adc_h, struct sample *out) {
	const int32_t t_a = (((adc_t >> 3) - cal->t1 * 2) * cal->t2) >> 11;
	const int32_t t_delta = (adc_t >> 4) - cal->t1;
	const int32_t t_b = (((t_delta * t_delta) >> 12) * cal->t3) >> 14;
	const int32_t t_fine = t_a + t_b;
	out->temperature = (t_fine * 5 + 128) >> 8;

	/* Multiplications replace left shifts of possibly negative values. */
	const int64_t d = (int64_t) t_fine - 128000;
	int64_t offset = d * d * cal->p6;
	offset += d * cal->p5 * (INT64_C(1) << 17);
	offset += cal->p4 * (INT64_C(1) << 35);
	int64_t scale = ((d * d * cal->p3) >> 8) + d * cal->p2 * (INT64_C(1) << 12);
	scale = (((INT64_C(1) << 47) + scale) * cal->p1) >> 33;
	if (scale == 0) return false;
	int64_t p = 1048576 - adc_p;
	p = ((p * (INT64_C(1) << 31) - offset) * 3125) / scale;
	const int64_t p_a = (cal->p9 * (p >> 13) * (p >> 13)) >> 25;
	const int64_t p_b = (cal->p8 * p) >> 19;
	p = ((p + p_a + p_b) >> 8) + cal->p7 * INT64_C(16);
	out->pressure = (uint32_t) p;

	const int32_t x = t_fine - 76800;
	const int32_t linear = (adc_h * 16384 - cal->h4 * 1048576 - cal->h5 * x + 16384) >> 15;
	int32_t gain = (x * cal->h6) >> 10;
	gain = (gain * (((x * cal->h3) >> 11) + 32768)) >> 10;
	gain = ((gain + 2097152) * cal->h2 + 8192) >> 14;
	int32_t h = linear * gain;
	h -= ((((h >> 15) * (h >> 15)) >> 7) * cal->h1) >> 4;
	if (h < 0) h = 0;
	if (h > 419430400) h = 419430400;
	out->humidity = (uint32_t) (h >> 12);
	return true;
}

/* Check the arithmetic against a fixed vector; needs no hardware. */
static int self_test(void) {
	const struct calibration cal = { .t1 = 27504,
		                             .t2 = 26435,
		                             .t3 = -1000,
		                             .p1 = 36477,
		                             .p2 = -10685,
		                             .p3 = 3024,
		                             .p4 = 2855,
		                             .p5 = 140,
		                             .p6 = -7,
		                             .p7 = 15500,
		                             .p8 = -14600,
		                             .p9 = 6000,
		                             .h1 = 75,
		                             .h2 = 370,
		                             .h3 = 0,
		                             .h4 = 313,
		                             .h5 = 50,
		                             .h6 = 30 };
	struct sample s;
	const bool passed = compensate(&cal, 519888, 415148, 30000, &s) && s.temperature == 2508 && s.pressure == 25767233u && s.humidity == 57552u;
	puts(passed ? "self-test passed" : "self-test FAILED");
	return passed ? EXIT_SUCCESS : EXIT_FAILURE;
}

static int check(int result, const char *what) {
	if (result < 0) fprintf(stderr, "%s: %s\n", what, strerror(-result));
	return result;
}

static int measure(const struct bus *bus) {
	uint8_t id = 0;
	if (check(read_registers(bus, REG_ID, &id, 1), "read chip id") < 0) return EXIT_FAILURE;
	if (id != CHIP_ID) {
		fprintf(stderr, "unexpected chip id 0x%02X (want 0x%02X)\n", id, CHIP_ID);
		return EXIT_FAILURE;
	}

	struct calibration cal;
	/* Sleep first: config writes may be ignored in normal mode. */
	if (check(write_register(bus, REG_CTRL_MEAS, 0), "enter sleep mode") < 0 ||
	    check(wait_status_clear(bus, STATUS_IM_UPDATE), "wait for NVM copy") < 0 || check(read_calibration(bus, &cal), "read calibration") < 0 ||
	    check(write_register(bus, REG_CONFIG, 0), "write config") < 0 ||
	    check(write_register(bus, REG_CTRL_HUM, CTRL_HUM_X1), "write ctrl_hum") < 0 ||
		
	    check(write_register(bus, REG_CTRL_MEAS, CTRL_MEAS_FORCED_X1), "start measurement") < 0)
		return EXIT_FAILURE;

	sleep_ms(MEASURE_DELAY_MS);
	uint8_t d[8];
	if (check(wait_status_clear(bus, STATUS_MEASURING), "wait for measurement") < 0 ||
	    check(read_registers(bus, REG_DATA, d, sizeof(d)), "read data") < 0)
		return EXIT_FAILURE;

	const int32_t adc_p = (d[0] << 12) | (d[1] << 4) | (d[2] >> 4);
	const int32_t adc_t = (d[3] << 12) | (d[4] << 4) | (d[5] >> 4);
	const int32_t adc_h = (d[6] << 8) | d[7];
	/* These are the values of a skipped or never completed measurement. */
	if (adc_p == 0x80000 || adc_t == 0x80000 || adc_h == 0x8000) {
		fprintf(stderr, "sensor returned no measurement\n");
		return EXIT_FAILURE;
	}

	struct sample s;
	if (!compensate(&cal, adc_t, adc_p, adc_h, &s)) {
		fprintf(stderr, "invalid calibration data\n");
		return EXIT_FAILURE;
	}
	printf("Temperature: %.2f degC\n", s.temperature / 100.0);
	printf("Pressure:    %.2f Pa\n", s.pressure / 256.0);
	printf("Humidity:    %.2f %%RH\n", s.humidity / 1024.0);
	return EXIT_SUCCESS;
}

int main(int argc, char **argv) {
	if (argc == 2 && strcmp(argv[1], "--self-test") == 0) return self_test();
	if (argc != 3) {
		fprintf(stderr, "usage: %s /dev/i2c-N 0x76|0x77\n       %s --self-test\n", argv[0], argv[0]);
		return EXIT_FAILURE;
	}

	char *end = NULL;
	errno = 0;
	const unsigned long address = strtoul(argv[2], &end, 0);
	if (errno != 0 || end == argv[2] || *end != '\0' || address > 0x7F) {
		fprintf(stderr, "invalid 7-bit I2C address: %s\n", argv[2]);
		return EXIT_FAILURE;
	}

	struct bus bus = { .address = (uint16_t) address };
	bus.fd = open(argv[1], O_RDWR | O_CLOEXEC);
	if (bus.fd < 0) {
		fprintf(stderr, "open %s: %s\n", argv[1], strerror(errno));
		return EXIT_FAILURE;
	}
	const int status = measure(&bus);
	close(bus.fd);
	return status;
}
