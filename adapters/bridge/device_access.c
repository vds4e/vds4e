#define _GNU_SOURCE

#include "device_access.h"

#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <pwd.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <unistd.h>

#define DEVICE_MODE 0660

/* Accepts only a decimal, non-root user ID that has an account. */
static bool user_from_environment(const char *variable, vds_device_owner_t *owner) {
	const char *text = getenv(variable);
	if (text == NULL || *text < '0' || *text > '9') return false;
	char *end = NULL;
	errno = 0;
	const unsigned long value = strtoul(text, &end, 10);
	if (errno != 0 || *end != '\0' || value == 0UL || value >= (unsigned long) (uid_t) -1) return false;
	const struct passwd *account = getpwuid((uid_t) value);
	if (account == NULL) return false;
	owner->uid = account->pw_uid;
	owner->gid = account->pw_gid;
	return true;
}

vds_device_owner_t vds_device_access_owner(pid_t parent_pid) {
	vds_device_owner_t owner = { .uid = 0, .gid = 0 };
	if (parent_pid > 0) {
		char path[64];
		struct stat status;
		(void) snprintf(path, sizeof(path), "/proc/%ld", (long) parent_pid);
		if (stat(path, &status) == 0 && status.st_uid != 0) {
			owner.uid = status.st_uid;
			owner.gid = status.st_gid;
			return owner;
		}
	}
	if (user_from_environment("SUDO_UID", &owner) || user_from_environment("PKEXEC_UID", &owner)) return owner;
	(void) user_from_environment(VDS4E_DEVICE_UID, &owner);
	const struct group *group = getgrnam(VDS4E_DEVICE_GROUP);
	if (group != NULL) owner.gid = group->gr_gid;
	return owner;
}

int vds_device_access_read_number(const char *attribute, dev_t *number) {
	FILE *file = fopen(attribute, "re");
	if (file == NULL) return -1;
	unsigned int major_number = 0U;
	unsigned int minor_number = 0U;
	const int fields = fscanf(file, "%u:%u", &major_number, &minor_number);
	(void) fclose(file);
	if (fields != 2) {
		errno = EINVAL;
		return -1;
	}
	*number = makedev(major_number, minor_number);
	return 0;
}

int vds_device_access_apply(const char *path, dev_t expected, const vds_device_owner_t *owner) {
	/* O_PATH pins the inode without calling the driver's open(). */
	const int fd = open(path, O_PATH | O_NOFOLLOW | O_CLOEXEC);
	if (fd < 0) return -1;
	int result = -1;
	struct stat status;
	if (fstat(fd, &status) == 0) {
		if (!S_ISCHR(status.st_mode) || status.st_rdev != expected) {
			errno = ENODEV;
		} else if (fchownat(fd, "", owner->uid, owner->gid, AT_EMPTY_PATH) == 0) {
			/* fchmod() rejects O_PATH descriptors. */
			char pinned[64];
			(void) snprintf(pinned, sizeof(pinned), "/proc/self/fd/%d", fd);
			result = chmod(pinned, DEVICE_MODE);
		}
	}
	const int saved_errno = errno;
	(void) close(fd);
	errno = saved_errno;
	return result;
}

int vds_device_access_grant(const char *path, dev_t expected, pid_t parent_pid) {
	if (geteuid() != 0) return 0;
	const vds_device_owner_t owner = vds_device_access_owner(parent_pid);
	if (vds_device_access_apply(path, expected, &owner) != 0) {
		fprintf(stderr, "cannot set access to '%s': %s\n", path, strerror(errno));
		return -1;
	}
	if (owner.uid == 0 && owner.gid == 0) { fprintf(stderr, "group '%s' does not exist; only root can open '%s'\n", VDS4E_DEVICE_GROUP, path); }
	return 0;
}

int vds_device_access_grant_cuse(const char *device_name, pid_t parent_pid) {
	char attribute[256];
	char path[256];
	dev_t number = 0;
	if (geteuid() != 0) return 0;
	if (snprintf(attribute, sizeof(attribute), "/sys/class/cuse/%s/dev", device_name) >= (int) sizeof(attribute) ||
	    snprintf(path, sizeof(path), "/dev/%s", device_name) >= (int) sizeof(path)) {
		errno = ENAMETOOLONG;
		return -1;
	}
	if (vds_device_access_read_number(attribute, &number) != 0) {
		fprintf(stderr, "cannot identify CUSE device '%s': %s\n", device_name, strerror(errno));
		return -1;
	}
	return vds_device_access_grant(path, number, parent_pid);
}
