#include "options.hpp"

#include <algorithm>
#include <charconv>
#include <cstdlib>

namespace termfarm {

std::filesystem::path CliOptions::default_save_file_path() {
    namespace fs = std::filesystem;
    fs::path base;
#if defined(_WIN32)
    if (const char* dir = std::getenv("LOCALAPPDATA"); dir && *dir) base = dir;
#elif defined(__APPLE__)
    if (const char* home = std::getenv("HOME"); home && *home) base = fs::path(home) / "Library" / "Application Support";
#else
    if (const char* dir = std::getenv("XDG_DATA_HOME"); dir && *dir) {
        base = dir;
    } else if (const char* home = std::getenv("HOME"); home && *home) {
        base = fs::path(home) / ".local" / "share";
    }
#endif
    if (base.empty()) base = ".";
    return base / "WasmGameQueue" / "TermFarm" / "termfarm-session.wgqi";
}

bool CliOptions::is_help_requested(const std::vector<std::string>& args) {
    return std::any_of(args.begin(), args.end(), [](const std::string& a) { return a == "-h" || a == "--help" || a == "-?"; });
}

namespace {

template <class T>
bool parse_number(const std::string& text, T& out) {
    auto [ptr, ec] = std::from_chars(text.data(), text.data() + text.size(), out);
    return ec == std::errc() && ptr == text.data() + text.size();
}

} // namespace

CliOptions CliOptions::parse(const std::vector<std::string>& args) {
    CliOptions options;
    options.save_file_path = default_save_file_path();

    for (std::size_t i = 0; i < args.size(); ++i) {
        const std::string& arg = args[i];
        bool has_value = i + 1 < args.size();
        if (arg == "--new") {
            options.start_fresh = true;
        } else if (arg == "--no-save") {
            options.save_file_path = std::nullopt;
        } else if (arg == "--paused") {
            options.enable_live_clock = false;
        } else if (arg == "--frame") {
            options.frame = true;
        } else if (arg == "--save" && has_value) {
            options.save_file_path = std::filesystem::path(args[++i]);
            options.save_path_given = true;
        } else if (arg == "--artifacts" && has_value) {
            options.artifacts_dir = std::filesystem::path(args[++i]);
        } else if (arg == "--seed" && has_value) {
            std::uint64_t seed = 0;
            if (parse_number(args[i + 1], seed)) {
                options.initial_seed = seed;
                ++i;
            }
        } else if (arg == "--keys" && has_value) {
            options.keys = args[++i];
        } else if (arg == "--tab" && has_value) {
            options.tab = args[++i];
        } else if (arg == "--size" && has_value) {
            const std::string& size = args[i + 1];
            auto x = size.find('x');
            int columns = 0, rows = 0;
            if (x != std::string::npos && parse_number(size.substr(0, x), columns) && parse_number(size.substr(x + 1), rows) &&
                columns > 0 && rows > 0) {
                options.columns = columns;
                options.rows = rows;
                ++i;
            }
        }
    }
    return options;
}

const char* CliOptions::usage() {
    return "TermFarm CLI - WasmGameQueue Edition (C++20 runtime + termbox2 TUI)\n"
           "\n"
           "Usage:\n"
           "  termfarm [options]\n"
           "\n"
           "Options:\n"
           "  --new              Start a fresh farm session instead of resuming the saved .wgqi queue\n"
           "  --seed <u64>       Deterministic PRNG seed for a new session (default: 20261129)\n"
           "  --save <path>      Custom .wgqi offline replay archive path\n"
           "  --no-save          Run in memory without reading or writing a save file\n"
           "  --paused           Start with the 1 Hz live clock paused\n"
           "  --artifacts <dir>  Artifact catalog directory (default: examples/termfarm/artifacts, or $TERMFARM_ARTIFACTS)\n"
           "  --frame            Headless: play --keys, print one frame as text and exit (no terminal needed)\n"
           "  --keys <chars>     Key presses for --frame, for example \"1p\" (the keys listed in the footer)\n"
           "  --tab <name>       Tab to show for --frame: farm, inventory, market or queue\n"
           "  --size <WxH>       Frame size for --frame (default 100x36)\n"
           "  -h, --help         Show this help text";
}

} // namespace termfarm
