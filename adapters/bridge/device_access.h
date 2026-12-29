#ifndef VDS4E_DEVICE_ACCESS_H
#define VDS4E_DEVICE_ACCESS_H

#include <sys/types.h>

/* Group that may open the devices of a service running as root. */
#define VDS4E_DEVICE_GROUP "vds4e"
/* Environment variable with the user ID that owns the devices of such a service. */
#define VDS4E_DEVICE_UID "VDS4E_DEVICE_UID"

typedef struct {
	uid_t uid;
	gid_t gid;
} vds_device_owner_t;

/*
 * Selects who may open a device created by a helper running as root:
 * 1. the user that owns the parent process, when parent_pid is positive;
 * 2. the user that started the helper through sudo or pkexec;
 * 3. the user in VDS4E_DEVICE_UID, or root, together with VDS4E_DEVICE_GROUP if
 *    that group exists.
 */
vds_device_owner_t vds_device_access_owner(pid_t parent_pid);

/* Reads the MAJOR:MINOR text of a sysfs "dev" attribute. Returns 0, or -1 with errno set. */
int vds_device_access_read_number(const char *attribute, dev_t *number);

/*
 * Sets owner and mode 0660 on a character device. The node is left unchanged
 * (-1, errno ENODEV) unless its device number is the expected one, so a real
 * host device with the same path is never touched.
 */
int vds_device_access_apply(const char *path, dev_t expected, const vds_device_owner_t *owner);

/*
 * Gives the selected owner access to a device and reports failures on stderr.
 * Does nothing without root: the invoking user then already owns the device.
 */
int vds_device_access_grant(const char *path, dev_t expected, pid_t parent_pid);

/* The same for a CUSE device, identified through /sys/class/cuse. */
int vds_device_access_grant_cuse(const char *device_name, pid_t parent_pid);

#endif
