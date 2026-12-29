/*
 * Lets the helper run on an ordinary directory tree. The mkdir and rmdir
 * wrappers add and drop the attribute files that configfs manages.
 */
#ifndef FAKE_CONFIGFS_H
#define FAKE_CONFIGFS_H

#include <stdio.h>
#include <stdlib.h>

#define CHECK(condition)                                                    \
	do {                                                                    \
		if (!(condition)) {                                                 \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
			exit(EXIT_FAILURE);                                             \
		}                                                                   \
	} while (0)

/* When set, activated devices report this chip, which never gets a node. */
extern const char *fake_configfs_chip_name;
/* When set, runs right after a device directory was created. */
extern void (*fake_configfs_device_created)(void);

#endif
