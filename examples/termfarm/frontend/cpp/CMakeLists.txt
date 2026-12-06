cmake_minimum_required(VERSION 3.21)
project(termfarm_cpp VERSION 0.1.0 LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

option(TERMFARM_BUILD_TESTS "Build the TermFarm C++ tests" ON)

# The C++20 WasmGameQueue runtime (also fetches/locates the Wasmtime C API; see runtimes/cpp/README.md).
set(WGQ_BUILD_TESTS OFF CACHE BOOL "" FORCE)
add_subdirectory(${CMAKE_CURRENT_SOURCE_DIR}/../../../../runtimes/cpp ${CMAKE_CURRENT_BINARY_DIR}/runtime)

# Where the game logic artifacts live when the binary is run from elsewhere (see TermFarmCatalog::default_artifacts_dir).
set(TERMFARM_ARTIFACTS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../artifacts")
cmake_path(NORMAL_PATH TERMFARM_ARTIFACTS_DIR)

function(termfarm_warnings target)
    if(MSVC)
        target_compile_options(${target} PRIVATE /W4 /permissive- /utf-8)
        target_compile_definitions(${target} PRIVATE _CRT_SECURE_NO_WARNINGS)
    else()
        target_compile_options(${target} PRIVATE -Wall -Wextra -Wpedantic)
    endif()
endfunction()

# Game controller and typed data model: no terminal needed.
add_library(termfarm_client STATIC src/model.cpp src/controller.cpp src/options.cpp)
target_include_directories(termfarm_client PUBLIC src)
target_link_libraries(termfarm_client PUBLIC wgq::runtime)
target_compile_definitions(termfarm_client PRIVATE TERMFARM_SOURCE_ARTIFACTS="${TERMFARM_ARTIFACTS_DIR}")
termfarm_warnings(termfarm_client)

# Cell canvas, app state and screens: draws onto an abstract Canvas.
add_library(termfarm_ui STATIC src/canvas.cpp src/app.cpp src/ui.cpp)
target_link_libraries(termfarm_ui PUBLIC termfarm_client)
termfarm_warnings(termfarm_ui)

add_executable(termfarm src/main.cpp)
target_link_libraries(termfarm PRIVATE termfarm_ui)
termfarm_warnings(termfarm)
wgq_copy_runtime_dlls(termfarm)

# termbox2 is a single-header POSIX library: it is not available on native Windows (use WSL there).
if(NOT WIN32)
    set(TERMBOX2_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../../runtimes/cpp/third_party" CACHE PATH "Directory containing termbox2.h")
    if(NOT EXISTS "${TERMBOX2_DIR}/termbox2.h")
        message(FATAL_ERROR "termbox2.h not found in ${TERMBOX2_DIR}. Run runtimes/cpp/scripts/fetch-deps.ps1 or set -DTERMBOX2_DIR=<dir>.")
    endif()
    add_library(termfarm_terminal STATIC src/termbox_canvas.cpp src/termbox_impl.c)
    target_include_directories(termfarm_terminal PUBLIC "${TERMBOX2_DIR}")
    target_link_libraries(termfarm_terminal PUBLIC termfarm_ui)
    set_source_files_properties(src/termbox_impl.c PROPERTIES COMPILE_OPTIONS "-w")
    target_link_libraries(termfarm PRIVATE termfarm_terminal)
else()
    message(STATUS "termbox2 needs a POSIX terminal: the interactive TUI is not built on Windows; `termfarm --frame` still works.")
endif()

if(TERMFARM_BUILD_TESTS)
    enable_testing()
    add_subdirectory(tests)
endif()
