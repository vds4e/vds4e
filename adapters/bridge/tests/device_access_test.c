/* Runs without root: a PTY slave stands in for a character device the test user owns. */
#define _GNU_SOURCE

#include "device_access.h"

#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <pwd.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

#define CHECK(condition)                                                    \
	do {                                                                    \
		if (!(condition)) {                                                 \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
			return EXIT_FAILURE;                                            \
		}                                                                   \
	} while (0)

#define TEST_GROUP_ID 4242U

static bool group_exists;

struct group *__wrap_getgrnam(const char *name);
struct group *__wrap_getgrnam(const char *name) {
	static struct group group = { .gr_gid = TEST_GROUP_ID };
	(void) name;
	return group_exists ? &group : NULL;
}

static int test_owner(void) {
	vds_device_owner_t owner;
	char text[32];

	/* PID 1 is root's, like a system service that starts a helper. */
	(void) unsetenv("SUDO_UID");
	(void) unsetenv("PKEXEC_UID");
	(void) unsetenv(VDS4E_DEVICE_UID);
	group_exists = true;
	owner = vds_device_access_owner(1);
	CHECK(owner.uid == 0 && owner.gid == TEST_GROUP_ID);
	owner = vds_device_access_owner(0);
	CHECK(owner.uid == 0 && owner.gid == TEST_GROUP_ID);
	group_exists = false;
	owner = vds_device_access_owner(1);
	CHECK(owner.uid == 0 && owner.gid == 0);
	group_exists = true;

	static const char *const rejected[] = { "", "0", "-1", "+5", " 5", "5x", "4294967295", "99999999999999999999" };
	for (size_t index = 0U; index < sizeof(rejected) / sizeof(rejected[0]); ++index) {
		CHECK(setenv("SUDO_UID", rejected[index], 1) == 0);
		CHECK(setenv(VDS4E_DEVICE_UID, rejected[index], 1) == 0);
		owner = vds_device_access_owner(1);
		CHECK(owner.uid == 0 && owner.gid == TEST_GROUP_ID);
	}
	(void) unsetenv("SUDO_UID");
	(void) unsetenv(VDS4E_DEVICE_UID);

	const struct passwd *account = getpwuid(getuid());
	if (getuid() == 0 || account == NULL) return EXIT_SUCCESS;
	const gid_t primary = account->pw_gid;
	(void) snprintf(text, sizeof(text), "%lu", (unsigned long) getuid());
	static const char *const variables[] = { "SUDO_UID", "PKEXEC_UID" };
	for (size_t index = 0U; index < 2U; ++index) {
		CHECK(setenv(variables[index], text, 1) == 0);
		owner = vds_device_access_owner(1);
		CHECK(owner.uid == getuid() && owner.gid == primary);
		CHECK(unsetenv(variables[index]) == 0);
	}

	/* The user of a service shares its devices with the group. */
	CHECK(setenv(VDS4E_DEVICE_UID, text, 1) == 0);
	owner = vds_device_access_owner(1);
	CHECK(owner.uid == getuid() && owner.gid == TEST_GROUP_ID);
	group_exists = false;
	owner = vds_device_access_owner(1);
	CHECK(owner.uid == getuid() && owner.gid == primary);
	group_exists = true;
	CHECK(unsetenv(VDS4E_DEVICE_UID) == 0);

	/* A parent that runs as a user takes precedence over the environment. */
	CHECK(setenv("SUDO_UID", "1", 1) == 0);
	owner = vds_device_access_owner(getpid());
	CHECK(owner.uid == getuid() && owner.gid == getgid());
	CHECK(unsetenv("SUDO_UID") == 0);
	return EXIT_SUCCESS;
}

static int test_read_number(const char *directory) {
	static const struct {
		const char *text;
		int result;
	} cases[] = { { "240:7\n", 0 }, { "", -1 }, { "240\n", -1 }, { "x:7\n", -1 } };
	char path[256];
	(void) snprintf(path, sizeof(path), "%s/dev", directory);
	for (size_t index = 0U; index < sizeof(cases) / sizeof(cases[0]); ++index) {
		FILE *file = fopen(path, "w");
		CHECK(file != NULL);
		CHECK(fputs(cases[index].text, file) != EOF);
		CHECK(fclose(file) == 0);
		dev_t number = 0;
		CHECK(vds_device_access_read_number(path, &number) == cases[index].result);
		if (cases[index].result == 0) CHECK(number == makedev(240, 7));
	}
	CHECK(unlink(path) == 0);
	dev_t number = 0;
	CHECK(vds_device_access_read_number(path, &number) == -1 && errno == ENOENT);
	return EXIT_SUCCESS;
}

static int test_apply(const char *directory) {
	const vds_device_owner_t self = { .uid = getuid(), .gid = getgid() };
	struct stat status;
	const int master = posix_openpt(O_RDWR | O_NOCTTY);
	CHECK(master >= 0 && grantpt(master) == 0 && unlockpt(master) == 0);
	const char *slave = ptsname(master);
	CHECK(slave != NULL && stat(slave, &status) == 0);
	const dev_t number = status.st_rdev;
	const mode_t mode = status.st_mode;

	/* Another device behind the same path stays as it is. */
	CHECK(vds_device_access_apply(slave, number + 1U, &self) == -1 && errno == ENODEV);
	CHECK(stat(slave, &status) == 0 && status.st_mode == mode);

	CHECK(vds_device_access_apply(slave, number, &self) == 0);
	CHECK(stat(slave, &status) == 0);
	CHECK((status.st_mode & 07777) == 0660 && status.st_uid == self.uid && status.st_gid == self.gid);

	/* A symbolic link or a regular file is not followed or changed. */
	char path[256];
	(void) snprintf(path, sizeof(path), "%s/link", directory);
	CHECK(chmod(slave, 0600) == 0 && symlink(slave, path) == 0);
	CHECK(vds_device_access_apply(path, number, &self) == -1 && errno == ENODEV);
	CHECK(stat(slave, &status) == 0 && (status.st_mode & 07777) == 0600);
	CHECK(unlink(path) == 0);

	(void) snprintf(path, sizeof(path), "%s/file", directory);
	const int file = open(path, O_CREAT | O_EXCL | O_WRONLY | O_CLOEXEC, 0600);
	CHECK(file >= 0 && close(file) == 0);
	CHECK(vds_device_access_apply(path, 0, &self) == -1 && errno == ENODEV);
	CHECK(stat(path, &status) == 0 && (status.st_mode & 07777) == 0600);
	CHECK(unlink(path) == 0);
	CHECK(vds_device_access_apply(path, 0, &self) == -1 && errno == ENOENT);

	/* Without root the helper leaves its own device alone. */
	if (geteuid() != 0) {
		CHECK(vds_device_access_grant(slave, number + 1U, 1) == 0);
		CHECK(vds_device_access_grant(slave, number, 1) == 0);
		CHECK(stat(slave, &status) == 0 && (status.st_mode & 07777) == 0600);
	}
	CHECK(close(master) == 0);
	return EXIT_SUCCESS;
}

int main(void) {
	const char *base = getenv("TMPDIR");
	char directory[128];
	if (snprintf(directory, sizeof(directory), "%s/vds4e-access.XXXXXX", base != NULL ? base : "/tmp") >= (int) sizeof(directory) ||
	    mkdtemp(directory) == NULL) {
		perror("create test directory");
		return EXIT_FAILURE;
	}
	const bool passed = test_owner() == EXIT_SUCCESS && test_read_number(directory) == EXIT_SUCCESS && test_apply(directory) == EXIT_SUCCESS;
	if (passed && rmdir(directory) != 0) {
		perror("remove test directory");
		return EXIT_FAILURE;
	}
	return passed ? EXIT_SUCCESS : EXIT_FAILURE;
}
