cmake_minimum_required(VERSION 3.16)
project(vds4e_gpio_sim VERSION 0.1.0 LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)

set(VDS4E_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../..")
add_subdirectory("${VDS4E_ROOT}/adapters/bridge"
                 "${CMAKE_CURRENT_BINARY_DIR}/bridge")

add_executable(vds4e-gpio-sim
    main.c
    options.c
    configfs.c
    recovery.c
    runtime.c
    stop.c
)
target_include_directories(vds4e-gpio-sim PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}"
)
target_compile_options(vds4e-gpio-sim PRIVATE
    -Wall -Wextra -Wpedantic -Werror
)
target_link_libraries(vds4e-gpio-sim PRIVATE vds4e_adapter_bridge)

enable_testing()
add_test(NAME gpio-sim-help COMMAND vds4e-gpio-sim --help)
add_test(NAME gpio-sim-rejects-invalid-lines COMMAND vds4e-gpio-sim --lines 0)
set_tests_properties(gpio-sim-rejects-invalid-lines PROPERTIES WILL_FAIL TRUE)

foreach(test_name recovery early-stop)
    string(REPLACE "-" "_" test_source "${test_name}")
    set(test_target "gpio-sim-${test_name}-test")
    add_executable(${test_target}
        "tests/${test_source}_test.c"
        tests/fake_configfs.c
        configfs.c
        recovery.c
        stop.c
    )
    target_include_directories(${test_target} PRIVATE
        "${CMAKE_CURRENT_SOURCE_DIR}"
    )
    target_compile_options(${test_target} PRIVATE
        -Wall -Wextra -Wpedantic -Werror
    )
    target_link_options(${test_target} PRIVATE
        "LINKER:--wrap=mkdir,--wrap=rmdir"
    )
    target_link_libraries(${test_target} PRIVATE vds4e_adapter_bridge)
    add_test(NAME "gpio-sim-${test_name}" COMMAND ${test_target})
    set_tests_properties("gpio-sim-${test_name}" PROPERTIES TIMEOUT 60)
endforeach()
target_sources(gpio-sim-early-stop-test PRIVATE options.c runtime.c)
