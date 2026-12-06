#include <algorithm>
#include <chrono>
#include <cstdio>
#include <exception>
#include <filesystem>
#include <memory>
#include <string>
#include <vector>

#include "app.hpp"
#include "canvas.hpp"
#include "ui.hpp"

#if !defined(_WIN32)
#include "termbox_session.hpp"
#endif

using namespace termfarm;

namespace {

// Headless mode: plays the key presses, prints one frame as text and exits.
int run_frame(App& app, const CliOptions& options) {
    // A frame never writes the default save; pass --save to write one.
    if (!options.save_path_given) app.options.save_file_path = std::nullopt;
    if (options.tab == "farm") app.active_tab = Tab::Farm;
    if (options.tab == "inventory") app.active_tab = Tab::Inventory;
    if (options.tab == "market") app.active_tab = Tab::Market;
    if (options.tab == "queue") app.active_tab = Tab::Queue;

    for (char32_t ch : decode_utf8(options.keys)) {
        if (ch == U'\t') {
            app.handle_key({KeyCode::Tab, 0});
        } else {
            app.handle_key(KeyEvent::character(ch));
        }
        if (app.should_quit) break;
    }

    TextCanvas canvas(options.columns, options.rows);
    draw(canvas, app);
    std::fputs(canvas.to_string().c_str(), stdout);
    return 0;
}

#if !defined(_WIN32)

int run_terminal(App& app) {
    using Clock = std::chrono::steady_clock;
    constexpr auto kTick = std::chrono::seconds(1);

    TermboxSession terminal;
    std::string error;
    if (!terminal.start(error)) {
        std::fprintf(stderr, "terminal error: %s\n", error.c_str());
        return 1;
    }

    auto next_tick = Clock::now() + kTick;
    while (!app.should_quit) {
        draw(terminal.canvas(), app);
        terminal.present();

        auto remaining = std::chrono::duration_cast<std::chrono::milliseconds>(next_tick - Clock::now());
        KeyEvent key;
        if (terminal.poll_key(static_cast<int>(std::max<long long>(1, remaining.count())), key)) app.handle_key(key);

        // A late loop (or a suspended terminal) catches up one tick at a time, never in bursts.
        if (Clock::now() >= next_tick) {
            app.on_live_tick();
            next_tick = std::max(next_tick + kTick, Clock::now() + std::chrono::milliseconds(1));
        }
    }
    return 0;
}

#else

int run_terminal(App&) {
    std::fprintf(stderr,
                 "The interactive TUI uses termbox2, which needs a POSIX terminal (Linux, macOS or WSL).\n"
                 "Use --frame for a headless text frame on this platform.\n");
    return 1;
}

#endif

} // namespace

int main(int argc, char** argv) {
    std::vector<std::string> args(argv + 1, argv + argc);
    if (CliOptions::is_help_requested(args)) {
        std::puts(CliOptions::usage());
        return 0;
    }

    CliOptions options = CliOptions::parse(args);
    std::filesystem::path artifacts_dir =
        options.artifacts_dir ? *options.artifacts_dir : TermFarmCatalog::default_artifacts_dir(argc > 0 ? argv[0] : "");

    std::shared_ptr<const TermFarmCatalog> catalog;
    try {
        catalog = std::make_shared<const TermFarmCatalog>(TermFarmCatalog::load(artifacts_dir));
    } catch (const std::exception& e) {
        std::fprintf(stderr, "%s\n", e.what());
        std::fprintf(stderr, "Build the game logic artifacts first: pwsh -NoProfile -File examples/termfarm/gamelogic/build.ps1\n");
        return 1;
    }

    try {
        std::fprintf(stderr, "Loading WASM game component...\n");
        App app(SessionController(catalog), options);
        int result = options.frame ? run_frame(app, options) : run_terminal(app);
        app.save_archive_quietly();
        return result;
    } catch (const std::exception& e) {
        std::fprintf(stderr, "error: %s\n", e.what());
        return 1;
    }
}
