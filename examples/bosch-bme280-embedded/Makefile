CC ?= cc
CFLAGS ?= -O2 -g -Wall -Wextra -Wpedantic -Werror -std=c11

.PHONY: all check clean

all: bme280_read

bme280_read: bme280_read.c
	$(CC) $(CFLAGS) $< -o $@

check: bme280_read
	./bme280_read --self-test

clean:
	rm -f bme280_read
