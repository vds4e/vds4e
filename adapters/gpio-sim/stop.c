#define _POSIX_C_SOURCE 200809L

#include <signal.h>
#include <string.h>

#include "gpio_sim.h"

static volatile sig_atomic_t stop_requested;

static void handle_signal(int signal_number) {
	(void) signal_number;
	stop_requested = 1;
}

void vds4e_gpio_handle_stop_signals(void) {
	struct sigaction action;
	memset(&action, 0, sizeof(action));
	action.sa_handler = handle_signal;
	(void) sigemptyset(&action.sa_mask);
	(void) sigaction(SIGINT, &action, NULL);
	(void) sigaction(SIGTERM, &action, NULL);
}

bool vds4e_gpio_stop_requested(void) {
	return stop_requested != 0;
}
