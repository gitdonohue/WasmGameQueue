#pragma once

#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <vector>

namespace termfarm {

inline constexpr std::uint64_t kDefaultSeed = 20'261'129;

struct CliOptions {
    std::optional<std::filesystem::path> save_file_path;
    bool save_path_given = false; // --save was passed explicitly
    bool start_fresh = false;
    std::uint64_t initial_seed = kDefaultSeed;
    bool enable_live_clock = true;
    std::optional<std::filesystem::path> artifacts_dir;

    // Headless mode: play `keys`, print one frame as text and exit (no terminal needed).
    bool frame = false;
    std::string keys;
    std::string tab;
    int columns = 100;
    int rows = 36;

    // <local data dir>/WasmGameQueue/TermFarm/termfarm-session.wgqi, the same file the Rust and .NET clients use.
    static std::filesystem::path default_save_file_path();

    static bool is_help_requested(const std::vector<std::string>& args);
    // Unknown options are ignored, like the other TermFarm CLIs.
    static CliOptions parse(const std::vector<std::string>& args);

    static const char* usage();
};

} // namespace termfarm
