cmake_minimum_required(VERSION 3.21)
project(wasm_game_queue_cpp VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

option(WGQ_BUILD_TESTS "Build the runtime tests" ${PROJECT_IS_TOP_LEVEL})

# --- Wasmtime C API ----------------------------------------------------------------------------
# Run scripts/fetch-deps.ps1 to download it into third_party/, or point WGQ_WASMTIME_DIR at an
# extracted wasmtime-<version>-<target>-c-api release.
set(WGQ_WASMTIME_DIR "" CACHE PATH "Directory of an extracted Wasmtime C API release")
if(NOT WGQ_WASMTIME_DIR)
    file(GLOB _wgq_wasmtime_candidates LIST_DIRECTORIES true "${CMAKE_CURRENT_SOURCE_DIR}/third_party/wasmtime-*-c-api")
    list(SORT _wgq_wasmtime_candidates)
    list(REVERSE _wgq_wasmtime_candidates)
    if(_wgq_wasmtime_candidates)
        list(GET _wgq_wasmtime_candidates 0 WGQ_WASMTIME_DIR)
    endif()
endif()
if(NOT WGQ_WASMTIME_DIR OR NOT EXISTS "${WGQ_WASMTIME_DIR}/include/wasmtime.h")
    message(FATAL_ERROR "Wasmtime C API not found. Run runtimes/cpp/scripts/fetch-deps.ps1 or set -DWGQ_WASMTIME_DIR=<dir>.")
endif()
message(STATUS "Wasmtime C API: ${WGQ_WASMTIME_DIR}")

if(NOT TARGET wgq_wasmtime)
    if(WIN32)
        add_library(wgq_wasmtime SHARED IMPORTED GLOBAL)
        set_target_properties(wgq_wasmtime PROPERTIES
            IMPORTED_LOCATION "${WGQ_WASMTIME_DIR}/lib/wasmtime.dll"
            IMPORTED_IMPLIB "${WGQ_WASMTIME_DIR}/lib/wasmtime.dll.lib"
            INTERFACE_INCLUDE_DIRECTORIES "${WGQ_WASMTIME_DIR}/include")
    else()
        add_library(wgq_wasmtime STATIC IMPORTED GLOBAL)
        set_target_properties(wgq_wasmtime PROPERTIES
            IMPORTED_LOCATION "${WGQ_WASMTIME_DIR}/lib/libwasmtime.a"
            INTERFACE_INCLUDE_DIRECTORIES "${WGQ_WASMTIME_DIR}/include")
        # The static library needs the platform libraries Rust's std depends on.
        find_package(Threads REQUIRED)
        target_link_libraries(wgq_wasmtime INTERFACE Threads::Threads ${CMAKE_DL_LIBS} m)
    endif()
endif()

# Copies the shared libraries a target needs (Wasmtime on Windows) next to its executable.
function(wgq_copy_runtime_dlls target)
    if(WIN32)
        add_custom_command(TARGET ${target} POST_BUILD
            COMMAND ${CMAKE_COMMAND} -E copy_if_different "$<TARGET_FILE:wgq_wasmtime>" "$<TARGET_FILE_DIR:${target}>"
            VERBATIM)
    endif()
endfunction()

# --- Runtime library ---------------------------------------------------------------------------
add_library(wasm_game_queue
    src/sha256.cpp
    src/protocol.cpp
    src/wire.cpp
    src/json.cpp
    src/artifacts.cpp
    src/validation.cpp
    src/sequencer.cpp
    src/canonical_abi.cpp
    src/wit_types.cpp
    src/wasmtime_common.cpp
    src/wasmtime_sandbox.cpp
    src/wasmtime_component_sandbox.cpp)
add_library(wgq::runtime ALIAS wasm_game_queue)
target_include_directories(wasm_game_queue PUBLIC include PRIVATE src)
target_compile_features(wasm_game_queue PUBLIC cxx_std_20)
target_link_libraries(wasm_game_queue PUBLIC wgq_wasmtime)
if(MSVC)
    target_compile_options(wasm_game_queue PRIVATE /W4 /permissive- /utf-8)
    target_compile_definitions(wasm_game_queue PRIVATE _CRT_SECURE_NO_WARNINGS)
else()
    target_compile_options(wasm_game_queue PRIVATE -Wall -Wextra -Wpedantic)
endif()

if(WGQ_BUILD_TESTS)
    enable_testing()
    add_subdirectory(tests)
endif()
