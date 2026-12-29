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

	static const char *const layouts[] = { "bank1", "bank0/hog", "bank0/line", "bank0/line0x", "bank0/line0/hog" };
	for (size_t index = 0U; index < sizeof(layouts) / sizeof(layouts[0]); ++index) {
		char path[128];
		const bool nested = strcmp(layouts[index], "bank0/line0/hog") == 0;
		const bool in_bank = strncmp(layouts[index], "bank0/", 6U) == 0;
		make(DEVICE_NAME);
		if (in_bank) make(DEVICE_NAME "/bank0");
		if (nested) make(DEVICE_NAME "/bank0/line0");
		(void) snprintf(path, sizeof(path), DEVICE_NAME "/%s", layouts[index]);
		make(path);
		check_refused(DEVICE_NAME);
		CHECK(exists(path));
		drop(path);
		if (nested) drop(DEVICE_NAME "/bank0/line0");
		if (in_bank) drop(DEVICE_NAME "/bank0");
		drop(DEVICE_NAME);
	}
}

/* A helper without the directory lock is recognized by its command line. */
static void test_helper_without_lock_is_kept(void) {
	int ready[2];
	char byte = 0;
	CHECK(pipe(ready) == 0);
	const pid_t child = fork();
	CHECK(child >= 0);
	if (child == 0) {
		CHECK(dup2(ready[1], STDOUT_FILENO) >= 0);
		(void) close(ready[0]);
		(void) execl("/bin/sh", "/usr/bin/vds4e-gpio-sim", "-c", "echo; read -r line < \"$FIFO\"", "sh", "--name", DEVICE_NAME, (char *) NULL);
		_exit(127);
	}
	(void) close(ready[1]);
	CHECK(read(ready[0], &byte, 1U) == 1);
	(void) close(ready[0]);
	make(DEVICE_NAME);
	check_refused(DEVICE_NAME);
	CHECK(exists(DEVICE_NAME "/live"));
	kill_helper(child);

	const vds4e_gpio_config_t config = configuration(DEVICE_NAME, 1U);
	vds4e_gpio_chip_t chip;
	provision(&config, &chip);
	CHECK(chip.created);
	CHECK(vds4e_gpio_chip_destroy(&config, &chip) == 0);
}

int main(void) {
	const char *base = getenv("TMPDIR");
	char fifo[160];
	CHECK(snprintf(root, sizeof(root), "%s/vds4e-gpio.XXXXXX", base != NULL ? base : "/tmp") < (int) sizeof(root));
	CHECK(mkdtemp(root) != NULL);
	(void) snprintf(fifo, sizeof(fifo), "%s.fifo", root);
	CHECK(mkfifo(fifo, 0600) == 0 && setenv("FIFO", fifo, 1) == 0);
	test_live_helper_is_kept_and_killed_helper_is_recovered();
	test_ending_helper_is_waited_for();
	test_partly_created_device_is_recovered();
	test_foreign_devices_are_kept();
	test_helper_without_lock_is_kept();
	CHECK(unlink(fifo) == 0 && rmdir(root) == 0);
	return EXIT_SUCCESS;
}
