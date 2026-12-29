/* SIGTERM that arrives while the helper still creates its kernel device. */
#define _GNU_SOURCE

#include <signal.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "fake_configfs.h"

/* The program itself, so its startup order is part of the test. */
#define main vds4e_gpio_main
#include "../main.c"
#undef main

static void terminate_self(void) {
	CHECK(raise(SIGTERM) == 0);
}

int main(void) {
	const char *base = getenv("TMPDIR");
	char root[128];
	char device[160];
	struct stat status;
	struct timespec begin;
	struct timespec end;
	CHECK(snprintf(root, sizeof(root), "%s/vds4e-gpio.XXXXXX", base != NULL ? base : "/tmp") < (int) sizeof(root));
	CHECK(mkdtemp(root) != NULL);
	(void) snprintf(device, sizeof(device), "%s/vds4e-early", root);

	CHECK(clock_gettime(CLOCK_MONOTONIC, &begin) == 0);
	const pid_t child = fork();
	CHECK(child >= 0);
	if (child == 0) {
		char *arguments[] = { "vds4e-gpio-sim",  "--name", "vds4e-early", "--label", "Test",     "--lines",      "2",
			                  "--configfs-root", root,     "--device-id", "bank",    "--socket", "/nonexistent", NULL };
		fake_configfs_chip_name = "gpiochip-vds4e-test\n";
		fake_configfs_device_created = terminate_self;
		exit(vds4e_gpio_main((int) (sizeof(arguments) / sizeof(arguments[0])) - 1, arguments));
	}
	int result = 0;
	CHECK(waitpid(child, &result, 0) == child);
	CHECK(clock_gettime(CLOCK_MONOTONIC, &end) == 0);
	CHECK(WIFEXITED(result));
	CHECK(stat(device, &status) != 0);
	/* The wait for the missing chip node ends as well. */
	CHECK(end.tv_sec - begin.tv_sec < 3);
	CHECK(rmdir(root) == 0);
	return EXIT_SUCCESS;
}
