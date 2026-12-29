/*
 * A quick server restart: the interface of the previous helper still exists.
 * No interface is created, because the test reports its own interface state.
 */
#define main vds4e_tap_main
#include "../main.c"
#undef main

#define CHECK(condition)                                                    \
	do {                                                                    \
		if (!(condition)) {                                                 \
			fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #condition); \
			exit(EXIT_FAILURE);                                             \
		}                                                                   \
	} while (0)

unsigned int __wrap_if_nametoindex(const char *name);
vds_status_t __wrap_vds_adapter_bridge_connect(vds_adapter_bridge_t *bridge, const char *path);

static unsigned int checks_until_gone;

unsigned int __wrap_if_nametoindex(const char *name) {
	CHECK(strcmp(name, "vds9999") == 0);
	if (checks_until_gone == 0U) return 0U;
	--checks_until_gone;
	return 7U;
}

vds_status_t __wrap_vds_adapter_bridge_connect(vds_adapter_bridge_t *bridge, const char *path) {
	(void) bridge;
	(void) path;
	return VDS_OK;
}

int main(void) {
	checks_until_gone = 0U;
	CHECK(interface_disappears("vds9999"));
	checks_until_gone = 5U;
	CHECK(interface_disappears("vds9999"));

	/* An interface that stays is refused, never taken over. */
	checks_until_gone = 1000U;
	char *arguments[] = { "vds4e-ethernet-tap", "--device-id", "host", "--socket", "/nonexistent", "--ifname", "vds9999", NULL };
	CHECK(vds4e_tap_main(7, arguments) == 1);
	CHECK(checks_until_gone > 900U && checks_until_gone < 1000U);
	return EXIT_SUCCESS;
}
