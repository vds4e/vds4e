cmake_minimum_required(VERSION 3.16)
project(vds4e_adapter_bridge VERSION 0.1.0 LANGUAGES C)

add_library(vds4e_adapter_bridge STATIC
    adapter_bridge.c
    bridge_codec.c
    bridge_io.c
    spi_bridge.c
    i2c_bridge.c
    gpio_bridge.c
    uart_bridge.c
    ethernet_bridge.c
    device_access.c
)
target_include_directories(vds4e_adapter_bridge PUBLIC
    "${CMAKE_CURRENT_SOURCE_DIR}"
)
target_compile_features(vds4e_adapter_bridge PUBLIC c_std_11)
target_compile_options(vds4e_adapter_bridge PRIVATE
    -Wall -Wextra -Wpedantic -Werror
)

# The adapters include this directory; only a standalone build adds the tests.
if(CMAKE_SOURCE_DIR STREQUAL CMAKE_CURRENT_SOURCE_DIR)
    enable_testing()
    add_executable(device-access-test tests/device_access_test.c)
    target_compile_options(device-access-test PRIVATE
        -Wall -Wextra -Wpedantic -Werror
    )
    target_link_libraries(device-access-test PRIVATE vds4e_adapter_bridge)
    # The test controls whether the device group exists.
    target_link_options(device-access-test PRIVATE "LINKER:--wrap=getgrnam")
    add_test(NAME device-access COMMAND device-access-test)
endif()
