add_executable(wgq_tests
    test_main.cpp
    protocol_tests.cpp
    abi_tests.cpp
    sandbox_tests.cpp
    termfarm_tests.cpp)
target_link_libraries(wgq_tests PRIVATE wasm_game_queue)
# The generated TermFarm model codecs (model.generated.hpp) decode the game data in termfarm_tests.cpp.
target_include_directories(wgq_tests PRIVATE
    ${CMAKE_CURRENT_SOURCE_DIR}/../src
    ${CMAKE_CURRENT_SOURCE_DIR}/../../../examples/termfarm/frontend/cpp/src)
target_compile_definitions(wgq_tests PRIVATE
    WGQ_TERMFARM_ARTIFACTS="${CMAKE_CURRENT_SOURCE_DIR}/../../../examples/termfarm/artifacts")
if(MSVC)
    target_compile_options(wgq_tests PRIVATE /W4 /permissive- /utf-8)
endif()
wgq_copy_runtime_dlls(wgq_tests)
add_test(NAME wgq_tests COMMAND wgq_tests)
