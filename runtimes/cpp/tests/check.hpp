#pragma once

// A tiny test harness: TEST(name) { CHECK(...); } registers a case, run_all_tests() runs them.

#include <cstdio>
#include <exception>
#include <functional>
#include <string>
#include <vector>

namespace wgq_test {

struct TestCase {
    std::string name;
    std::function<void()> body;
};

inline std::vector<TestCase>& registry() {
    static std::vector<TestCase> cases;
    return cases;
}

struct Registrar {
    Registrar(std::string name, std::function<void()> body) { registry().push_back({std::move(name), std::move(body)}); }
};

struct CheckFailure {
    std::string message;
};

inline int run_all_tests(int argc, char** argv) {
    std::string filter = argc > 1 ? argv[1] : "";
    int failed = 0, ran = 0;
    for (const auto& test : registry()) {
        if (!filter.empty() && test.name.find(filter) == std::string::npos) continue;
        ++ran;
        try {
            test.body();
            std::printf("[ OK ] %s\n", test.name.c_str());
        } catch (const CheckFailure& f) {
            ++failed;
            std::printf("[FAIL] %s\n       %s\n", test.name.c_str(), f.message.c_str());
        } catch (const std::exception& e) {
            ++failed;
            std::printf("[FAIL] %s\n       unexpected exception: %s\n", test.name.c_str(), e.what());
        }
    }
    std::printf("%d test(s), %d failed\n", ran, failed);
    return failed == 0 ? 0 : 1;
}

} // namespace wgq_test

#define WGQ_CONCAT_INNER(a, b) a##b
#define WGQ_CONCAT(a, b) WGQ_CONCAT_INNER(a, b)

#define TEST(name)                                                                              \
    static void WGQ_CONCAT(test_body_, __LINE__)();                                             \
    static ::wgq_test::Registrar WGQ_CONCAT(test_registrar_, __LINE__)(name, WGQ_CONCAT(test_body_, __LINE__)); \
    static void WGQ_CONCAT(test_body_, __LINE__)()

#define CHECK(cond)                                                                             \
    do {                                                                                        \
        if (!(cond)) {                                                                          \
            throw ::wgq_test::CheckFailure{std::string(__FILE__) + ":" + std::to_string(__LINE__) + ": CHECK(" #cond ")"}; \
        }                                                                                       \
    } while (false)

#define CHECK_EQ(a, b)                                                                          \
    do {                                                                                        \
        if (!((a) == (b))) {                                                                    \
            throw ::wgq_test::CheckFailure{std::string(__FILE__) + ":" + std::to_string(__LINE__) + ": CHECK_EQ(" #a ", " #b ")"}; \
        }                                                                                       \
    } while (false)
