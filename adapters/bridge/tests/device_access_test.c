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
#include <unistd.h>

#define CHECK(condition)                                                    \
	do {                                                                    \
		if (!(condition)) {                                                 \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
			return EXIT_FAILURE;                                            \
		}                                                                   \
	} while (0)

#define TEST_GROUP_ID 4242U

struct group *__wrap_getgrnam(const char *name);
struct group *__wrap_getgrnam(const char *name) {
	static struct group group = { .gr_gid = TEST_GROUP_ID };
	(void) name;
	return &group;
}

static int test_owner(void) {
	vds_device_owner_t owner;
	char text[32];

	/* PID 1 is root's, like a system service that starts a helper. */
	(void) unsetenv("SUDO_UID");
	(void) unsetenv("PKEXEC_UID");
	(void) unsetenv(VDS4E_DEVICE_UID);
	owner = vds_device_access_owner(1);
	CHECK(owner.uid == 0 && owner.gid == TEST_GROUP_ID);

	static const char *const rejected[] = { "0", "-1", "5x", "4294967295", "99999999999999999999" };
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
	(void) snprintf(text, sizeof(text), "%lu", (unsigned long) getuid());
	/* The user of a service shares its devices with the group. */
	static const struct {
		const char *variable;
		bool group;
	} users[] = { { "SUDO_UID", false }, { "PKEXEC_UID", false }, { VDS4E_DEVICE_UID, true } };
	for (size_t index = 0U; index < 3U; ++index) {
		CHECK(setenv(users[index].variable, text, 1) == 0);
		owner = vds_device_access_owner(1);
		CHECK(owner.uid == getuid() && owner.gid == (users[index].group ? TEST_GROUP_ID : account->pw_gid));
		CHECK(unsetenv(users[index].variable) == 0);
	}

	/* A parent that runs as a user takes precedence over the environment. */
	CHECK(setenv("SUDO_UID", "1", 1) == 0);
	owner = vds_device_access_owner(getpid());
	CHECK(owner.uid == getuid() && owner.gid == getgid());
	CHECK(unsetenv("SUDO_UID") == 0);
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
	const bool passed = test_owner() == EXIT_SUCCESS && test_apply(directory) == EXIT_SUCCESS;
	if (passed && rmdir(directory) != 0) {
		perror("remove test directory");
		return EXIT_FAILURE;
	}
	return passed ? EXIT_SUCCESS : EXIT_FAILURE;
}
