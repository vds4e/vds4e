#define _GNU_SOURCE

#include "i2c_cuse.h"

#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/prctl.h>
#include <unistd.h>

static void *watch_parent(void *argument) {
  const pid_t pid = *(const pid_t *)argument;
  while (kill(pid, 0) == 0 || errno == EPERM) {
    sleep(1U);
  }
  if (errno == ESRCH) {
    (void)kill(getpid(), SIGTERM);
  }
  return NULL;
}

static int configure_lifecycle(vds4e_i2c_config_t *config) {
  if (prctl(PR_SET_PDEATHSIG, SIGTERM) != 0) {
    perror("failed to configure parent-death cleanup");
    return -1;
  }

  if (config->parent_pid > 0) {
    pthread_t watcher;
    if (pthread_create(&watcher, NULL, watch_parent, &config->parent_pid) != 0) {
      perror("failed to start parent watcher");
      return -1;
    }
    (void)pthread_detach(watcher);
  }
  return 0;
}

int main(int argc, char **argv) {
  vds4e_i2c_config_t config = {0};
  const int parsed = vds4e_i2c_parse_options(argc, argv, &config);
  if (parsed != 0) {
    if (parsed < 0) {
      vds4e_i2c_print_usage();
    }
    return parsed > 0 ? EXIT_SUCCESS : EXIT_FAILURE;
  }
  if (configure_lifecycle(&config) != 0) {
    return EXIT_FAILURE;
  }
  return vds4e_i2c_cuse_serve(argv[0], &config);
}
