#define _GNU_SOURCE

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "gpio_sim.h"

#define MANAGED_PREFIX     "vds4e-"
#define HELPER_NAME        "vds4e-gpio-sim"
#define ROOT_LOCK_ATTEMPTS 100U
#define IN_USE_ATTEMPTS    40U
#define RETRY_DELAY_NS     50000000L

typedef enum { RECOVERY_DONE, RECOVERY_IN_USE, RECOVERY_REFUSED } recovery_t;

typedef int (*visit_directory_t)(const char *path, const char *name);

static int open_directory(const char *path) {
	return open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
}

static void wait_before_retry(void) {
	const struct timespec delay = { .tv_sec = 0, .tv_nsec = RETRY_DELAY_NS };
	(void) nanosleep(&delay, NULL);
}

/* Serializes creation and recovery between helpers of the same configfs tree. */
static int lock_root(const char *root) {
	const int fd = open(root, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
	if (fd < 0) return -1;
	for (unsigned int attempt = 0U; attempt < ROOT_LOCK_ATTEMPTS; ++attempt) {
		if (flock(fd, LOCK_EX | LOCK_NB) == 0) return fd;
		if (errno != EWOULDBLOCK && errno != EINTR) break;
		if (vds4e_gpio_stop_requested()) {
			errno = EINTR;
			break;
		}
		wait_before_retry();
	}
	const int saved_errno = errno;
	(void) close(fd);
	errno = saved_errno;
	return -1;
}

/* Calls visit for every subdirectory; configfs attributes are regular files. */
static int for_each_directory(const char *path, visit_directory_t visit) {
	struct dirent **entries = NULL;
	const int count = scandir(path, &entries, NULL, alphasort);
	if (count < 0) return -1;
	int result = 0;
	for (int index = 0; index < count; ++index) {
		const char *name = entries[index]->d_name;
		if (result == 0 && strcmp(name, ".") != 0 && strcmp(name, "..") != 0) {
			char child[1024];
			struct stat status;
			if (snprintf(child, sizeof(child), "%s/%s", path, name) >= (int) sizeof(child)) {
				errno = ENAMETOOLONG;
				result = -1;
			} else if (lstat(child, &status) != 0) {
				result = -1;
			} else if (S_ISDIR(status.st_mode)) {
				result = visit(child, name);
			}
		}
		free(entries[index]);
	}
	free(entries);
	return result;
}

static int reject_directory(const char *path, const char *name) {
	(void) path;
	(void) name;
	errno = EINVAL;
	return -1;
}

static int check_line(const char *path, const char *name) {
	const char *digits = name + strlen("line");
	if (strncmp(name, "line", strlen("line")) != 0 || *digits == '\0' || digits[strspn(digits, "0123456789")] != '\0') {
		return reject_directory(path, name);
	}
	return for_each_directory(path, reject_directory);
}

static int check_bank(const char *path, const char *name) {
	if (strcmp(name, "bank0") != 0) return reject_directory(path, name);
	return for_each_directory(path, check_line);
}

static int remove_line(const char *path, const char *name) {
	(void) name;
	return rmdir(path);
}

static int remove_bank(const char *path, const char *name) {
	(void) name;
	return for_each_directory(path, remove_line) == 0 ? rmdir(path) : -1;
}

static int remove_device(const char *path) {
	char attribute[768];
	char live[16];
	(void) snprintf(attribute, sizeof(attribute), "%s/live", path);
	if (vds4e_gpio_read_attribute(attribute, live, sizeof(live)) != 0) {
		if (errno != ENOENT) return -1;
	} else if (strcmp(live, "0") != 0 && vds4e_gpio_write_attribute(attribute, "0") != 0) {
		return -1;
	}
	return for_each_directory(path, remove_bank) == 0 ? rmdir(path) : -1;
}

/*
 * Helpers from releases without the directory lock are found by their command
 * line. sudo and pkexec carry the same arguments but another program name.
 * Returns 1 when a helper uses the name, 0 when none does and -1 when unknown.
 */
static int helper_is_running(const char *device_name) {
	DIR *processes = opendir("/proc");
	if (processes == NULL) return -1;
	int result = 0;
	const struct dirent *entry;
	while (result == 0 && (entry = readdir(processes)) != NULL) {
		if (entry->d_name[strspn(entry->d_name, "0123456789")] != '\0' || strtol(entry->d_name, NULL, 10) == (long) getpid()) continue;
		char path[300];
		(void) snprintf(path, sizeof(path), "/proc/%s/cmdline", entry->d_name);
		FILE *file = fopen(path, "re");
		if (file == NULL) {
			/* The process has ended. */
			if (errno == ENOENT || errno == ESRCH) continue;
			result = -1;
			break;
		}
		char *argument = NULL;
		size_t capacity = 0U;
		bool name_follows = false;
		for (size_t index = 0U; getdelim(&argument, &capacity, '\0', file) > 0; ++index) {
			if (index == 0U) {
				const char *separator = strrchr(argument, '/');
				if (strcmp(separator != NULL ? separator + 1 : argument, HELPER_NAME) != 0) break;
			} else if (name_follows && strcmp(argument, device_name) == 0) {
				result = 1;
				break;
			}
			name_follows = strcmp(argument, "--name") == 0;
		}
		free(argument);
		(void) fclose(file);
	}
	(void) closedir(processes);
	return result;
}

static recovery_t refuse(const char *path, const char *reason) {
	fprintf(stderr, "gpio-sim device '%s' already exists and was left unchanged: %s\n", path, reason);
	return RECOVERY_REFUSED;
}

static recovery_t recover_locked_device(const char *path, const char *device_name) {
	const int running = helper_is_running(device_name);
	if (running > 0) return RECOVERY_IN_USE;
	if (running < 0) return refuse(path, "cannot check for a running helper");
	if (for_each_directory(path, check_bank) != 0) return refuse(path, "its layout was not created by this helper");
	if (remove_device(path) != 0) {
		fprintf(stderr, "cannot remove leftover gpio-sim device '%s': %s\n", path, strerror(errno));
		return RECOVERY_REFUSED;
	}
	fprintf(stderr, "removed gpio-sim device '%s' left by a stopped helper\n", path);
	return RECOVERY_DONE;
}

static recovery_t recover_device(const char *path, const char *device_name) {
	if (strncmp(device_name, MANAGED_PREFIX, strlen(MANAGED_PREFIX)) != 0) {
		return refuse(path, "its name does not start with '" MANAGED_PREFIX "'");
	}
	const int fd = open_directory(path);
	/* The helper that used it has just removed it. */
	if (fd < 0) return errno == ENOENT ? RECOVERY_DONE : refuse(path, strerror(errno));
	recovery_t result;
	if (flock(fd, LOCK_EX | LOCK_NB) == 0) {
		result = recover_locked_device(path, device_name);
	} else {
		result = errno == EWOULDBLOCK ? RECOVERY_IN_USE : refuse(path, strerror(errno));
	}
	(void) close(fd);
	return result;
}

static int create_device(vds4e_gpio_chip_t *chip) {
	if (mkdir(chip->device_dir, 0755) != 0) {
		fprintf(stderr, "cannot create '%s': %s\n", chip->device_dir, strerror(errno));
		return -1;
	}
	chip->created = true;
	chip->lock_fd = open_directory(chip->device_dir);
	if (chip->lock_fd < 0 || flock(chip->lock_fd, LOCK_EX | LOCK_NB) != 0) {
		fprintf(stderr, "cannot lock '%s': %s\n", chip->device_dir, strerror(errno));
		return -1;
	}
	return 0;
}

int vds4e_gpio_device_claim(const vds4e_gpio_config_t *config, vds4e_gpio_chip_t *chip) {
	for (unsigned int attempt = 0U; attempt < IN_USE_ATTEMPTS && !vds4e_gpio_stop_requested(); ++attempt) {
		if (attempt > 0U) wait_before_retry();
		const int root_fd = lock_root(config->configfs_root);
		if (root_fd < 0) {
			fprintf(stderr, "cannot lock '%s': %s\n", config->configfs_root, strerror(errno));
			return -1;
		}
		struct stat status;
		recovery_t recovery = RECOVERY_DONE;
		if (lstat(chip->device_dir, &status) == 0) recovery = recover_device(chip->device_dir, config->name);
		const int result = recovery == RECOVERY_DONE ? create_device(chip) : -1;
		(void) close(root_fd);
		if (recovery != RECOVERY_IN_USE) return result;
	}
	if (vds4e_gpio_stop_requested()) {
		fprintf(stderr, "stopped before gpio-sim device '%s' was created\n", chip->device_dir);
	} else {
		(void) refuse(chip->device_dir, "another running helper uses it");
	}
	return -1;
}

void vds4e_gpio_device_release(vds4e_gpio_chip_t *chip) {
	if (chip->lock_fd >= 0) (void) close(chip->lock_fd);
	chip->lock_fd = -1;
}
