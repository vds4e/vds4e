#define _GNU_SOURCE

#include "fake_configfs.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "gpio_sim.h"

int __real_mkdir(const char *path, mode_t mode);
int __wrap_mkdir(const char *path, mode_t mode);
int __real_rmdir(const char *path);
int __wrap_rmdir(const char *path);

const char *fake_configfs_chip_name;
void (*fake_configfs_device_created)(void);

static void write_file(const char *directory, const char *name, const char *text) {
	char path[1024];
	(void) snprintf(path, sizeof(path), "%s/%s", directory, name);
	CHECK(vds4e_gpio_write_attribute(path, text) == 0);
}

int __wrap_mkdir(const char *path, mode_t mode) {
	const int result = __real_mkdir(path, mode);
	if (result != 0) return result;
	const char *bank = strstr(path, "/bank");
	if (bank == NULL) {
		write_file(path, "live", "0\n");
		write_file(path, "dev_name", "gpio-sim.test\n");
		if (fake_configfs_device_created != NULL) fake_configfs_device_created();
	} else if (strchr(bank + 1, '/') == NULL && fake_configfs_chip_name != NULL) {
		write_file(path, "chip_name", fake_configfs_chip_name);
	}
	return result;
}

int __wrap_rmdir(const char *path) {
	DIR *directory = opendir(path);
	if (directory == NULL) return -1;
	const struct dirent *entry;
	char live[16];
	char child[1024];
	(void) snprintf(child, sizeof(child), "%s/live", path);
	/* The kernel may refuse to remove an active device. */
	if (vds4e_gpio_read_attribute(child, live, sizeof(live)) == 0 && strcmp(live, "0") != 0) {
		(void) closedir(directory);
		errno = EBUSY;
		return -1;
	}
	while ((entry = readdir(directory)) != NULL) {
		if (entry->d_type == DT_REG) CHECK(unlinkat(dirfd(directory), entry->d_name, 0) == 0);
	}
	(void) closedir(directory);
	return __real_rmdir(path);
}
