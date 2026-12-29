/*
 * Device creation and recovery on an ordinary directory tree, see
 * fake_configfs.h.
 */
#define _GNU_SOURCE

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "fake_configfs.h"
#include "gpio_sim.h"

#define DEVICE_NAME "vds4e-test-gpio"

static char root[128];

static bool exists(const char *relative) {
	char path[1024];
	struct stat status;
	(void) snprintf(path, sizeof(path), "%s/%s", root, relative);
	return lstat(path, &status) == 0;
}

static void make(const char *relative) {
	char path[1024];
	(void) snprintf(path, sizeof(path), "%s/%s", root, relative);
	CHECK(mkdir(path, 0755) == 0);
}

static void drop(const char *relative) {
	char path[1024];
	(void) snprintf(path, sizeof(path), "%s/%s", root, relative);
	CHECK(rmdir(path) == 0);
}

static vds4e_gpio_config_t configuration(const char *name, size_t lines) {
	const vds4e_gpio_config_t config = { .name = name, .label = "Test", .configfs_root = root, .sysfs_root = root, .line_count = lines };
	return config;
}

/* No chip appears in the fake tree, so provisioning stops after activation. */
static void provision(const vds4e_gpio_config_t *config, vds4e_gpio_chip_t *chip) {
	memset(chip, 0, sizeof(*chip));
	chip->chip_fd = -1;
	chip->lock_fd = -1;
	CHECK(vds4e_gpio_chip_provision(config, chip) == -1);
}

static void check_refused(const char *name) {
	const vds4e_gpio_config_t config = configuration(name, 1U);
	vds4e_gpio_chip_t chip;
	provision(&config, &chip);
	CHECK(!chip.created && !chip.live);
	CHECK(vds4e_gpio_chip_destroy(&config, &chip) == 0);
}

/* Starts a helper that holds an active device until it is killed. */
static pid_t start_helper(size_t lines) {
	int ready[2];
	char byte = 0;
	CHECK(pipe(ready) == 0);
	const pid_t child = fork();
	CHECK(child >= 0);
	if (child == 0) {
		const vds4e_gpio_config_t config = configuration(DEVICE_NAME, lines);
		vds4e_gpio_chip_t chip;
		(void) close(ready[0]);
		provision(&config, &chip);
		CHECK(chip.created && chip.live);
		CHECK(write(ready[1], "x", 1U) == 1);
		for (;;)
			(void) pause();
	}
	(void) close(ready[1]);
	CHECK(read(ready[0], &byte, 1U) == 1);
	(void) close(ready[0]);
	return child;
}

static void kill_helper(pid_t child) {
	int status = 0;
	CHECK(kill(child, SIGKILL) == 0 && waitpid(child, &status, 0) == child && WIFSIGNALED(status));
}

static void test_live_helper_is_kept_and_killed_helper_is_recovered(void) {
	const vds4e_gpio_config_t config = configuration(DEVICE_NAME, 2U);
	vds4e_gpio_chip_t chip;
	char live[16];
	char path[1024];
	(void) snprintf(path, sizeof(path), "%s/" DEVICE_NAME "/live", root);

	const pid_t child = start_helper(3U);
	check_refused(DEVICE_NAME);
	CHECK(exists(DEVICE_NAME "/bank0/line2"));
	CHECK(vds4e_gpio_read_attribute(path, live, sizeof(live)) == 0 && strcmp(live, "1") == 0);

	kill_helper(child);
	CHECK(exists(DEVICE_NAME "/bank0/line2"));
	provision(&config, &chip);
	CHECK(chip.created && chip.live);
	CHECK(exists(DEVICE_NAME "/bank0/line1") && !exists(DEVICE_NAME "/bank0/line2"));
	CHECK(vds4e_gpio_chip_destroy(&config, &chip) == 0);
	CHECK(!exists(DEVICE_NAME) && chip.lock_fd == -1);
}

/* A server that restarts quickly meets the helper of the previous server. */
static void test_ending_helper_is_waited_for(void) {
	const vds4e_gpio_config_t config = configuration(DEVICE_NAME, 1U);
	const struct timespec delay = { .tv_sec = 0, .tv_nsec = 500000000L };
	vds4e_gpio_chip_t chip;
	const pid_t old = start_helper(1U);
	const pid_t killer = fork();
	CHECK(killer >= 0);
	if (killer == 0) {
		(void) nanosleep(&delay, NULL);
		(void) kill(old, SIGKILL);
		_exit(EXIT_SUCCESS);
	}
	provision(&config, &chip);
	CHECK(chip.created && chip.live);
	CHECK(vds4e_gpio_chip_destroy(&config, &chip) == 0);
	CHECK(waitpid(killer, NULL, 0) == killer && waitpid(old, NULL, 0) == old);
}

static void test_partly_created_device_is_recovered(void) {
	const vds4e_gpio_config_t config = configuration(DEVICE_NAME, 1U);
	vds4e_gpio_chip_t chip;
	make(DEVICE_NAME);
	provision(&config, &chip);
	CHECK(chip.created && chip.live);
	CHECK(vds4e_gpio_chip_destroy(&config, &chip) == 0);
	CHECK(!exists(DEVICE_NAME));
}

static void test_foreign_devices_are_kept(void) {
	make("other-chip");
	check_refused("other-chip");
	CHECK(exists("other-chip/live"));
	drop("other-chip");

	/* The helper creates only bank0 with numbered lines. */
	make(DEVICE_NAME);
	make(DEVICE_NAME "/bank0");
	make(DEVICE_NAME "/bank0/line0");
	make(DEVICE_NAME "/bank0/line0/hog");
	check_refused(DEVICE_NAME);
	CHECK(exists(DEVICE_NAME "/bank0/line0/hog"));
	drop(DEVICE_NAME "/bank0/line0/hog");
	drop(DEVICE_NAME "/bank0/line0");
	drop(DEVICE_NAME "/bank0");
	drop(DEVICE_NAME);
}

int main(void) {
	const char *base = getenv("TMPDIR");
	CHECK(snprintf(root, sizeof(root), "%s/vds4e-gpio.XXXXXX", base != NULL ? base : "/tmp") < (int) sizeof(root));
	CHECK(mkdtemp(root) != NULL);
	test_live_helper_is_kept_and_killed_helper_is_recovered();
	test_ending_helper_is_waited_for();
	test_partly_created_device_is_recovered();
	test_foreign_devices_are_kept();
	CHECK(rmdir(root) == 0);
	return EXIT_SUCCESS;
}
