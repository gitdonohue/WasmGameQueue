#include <cstdio>
#include <filesystem>

#include "canvas.hpp"
#include "check.hpp"
#include "ui.hpp"
#include "wgq/wasmtime_sandbox.hpp"

using namespace termfarm;

namespace {

std::string row(const TextCanvas& canvas, int y) { return canvas.line(y); }

bool contains(const std::string& haystack, const std::string& needle) { return haystack.find(needle) != std::string::npos; }

std::shared_ptr<const TermFarmCatalog> catalog() {
    static std::shared_ptr<const TermFarmCatalog> loaded = [] {
        std::filesystem::path dir = TERMFARM_TEST_ARTIFACTS;
        if (!std::filesystem::exists(dir / "catalog.json")) {
            std::printf("       (skipped: no TermFarm artifacts in %s)\n", dir.string().c_str());
            return std::shared_ptr<const TermFarmCatalog>();
        }
        return std::make_shared<const TermFarmCatalog>(TermFarmCatalog::load(dir));
    }();
    return loaded;
}

std::shared_ptr<wgq::GameComponentSandboxFactory> shared_factory() {
    static auto factory = std::make_shared<wgq::WasmtimeComponentSandboxFactory>();
    return factory;
}

CliOptions headless_options() {
    CliOptions options;
    options.save_file_path = std::nullopt;
    options.start_fresh = true;
    return options;
}

std::string render(App& app, int columns = 100, int rows = 36) {
    TextCanvas canvas(columns, rows);
    draw(canvas, app);
    return canvas.to_string();
}

void press(App& app, const std::string& keys) {
    for (char32_t ch : decode_utf8(keys)) app.handle_key(KeyEvent::character(ch));
}

} // namespace

TEST("utf8 round trips and widths") {
    std::string text = "a\xC3\xA9\xF0\x9F\x8C\xBE";
    CHECK_EQ(encode_utf8(decode_utf8(text)), text);
    CHECK_EQ(default_char_width(U'a'), 1);
    CHECK_EQ(default_char_width(U'\U0001F33E'), 2);
    CHECK_EQ(default_char_width(U'\u0301'), 0);
    CHECK_EQ(decode_utf8("\xFF").size(), 1u); // invalid bytes become U+FFFD
}

TEST("split distributes fixed and fill sizes") {
    auto rows = split_vertical({0, 0, 10, 20}, {5, 3, 0, 2});
    CHECK_EQ(rows.size(), 4u);
    CHECK(rows[0] == (Rect{0, 0, 10, 5}));
    CHECK(rows[1] == (Rect{0, 5, 10, 3}));
    CHECK(rows[2] == (Rect{0, 8, 10, 10}));
    CHECK(rows[3] == (Rect{0, 18, 10, 2}));

    auto columns = split_horizontal({0, 0, 10, 4}, {0, 0, 0});
    CHECK_EQ(columns[0].w + columns[1].w + columns[2].w, 10);
}

TEST("boxes, wide glyphs and wrapping render to text") {
    TextCanvas canvas(24, 8);
    Rect inner = box(canvas, {0, 0, 24, 8}, "Title", Style{}, Style{});
    CHECK(inner == (Rect{1, 1, 22, 6}));
    print(canvas, inner, inner.x, inner.y, "\xF0\x9F\x8C\xBE wheat", Style{});
    int lines = paragraph(canvas, {1, 2, 22, 4}, "alpha beta gamma delta epsilon zeta", Style{});
    CHECK_EQ(lines, 2);

    std::u32string top = decode_utf8(row(canvas, 0));
    CHECK_EQ(top.size(), 24u);
    CHECK(top.starts_with(U"╭─ Title ─"));
    CHECK(top.ends_with(U"─╮"));
    CHECK(contains(row(canvas, 1), "\xF0\x9F\x8C\xBE wheat"));
    CHECK(contains(row(canvas, 2), "alpha beta gamma delta"));
    CHECK(contains(row(canvas, 3), "epsilon zeta"));

    // Clipping: nothing escapes the clip rectangle.
    TextCanvas clipped(10, 1);
    int used = print(clipped, {0, 0, 5, 1}, 0, 0, "0123456789", Style{});
    CHECK_EQ(used, 5);
    CHECK_EQ(clipped.line(0), "01234");
}

TEST("gauge draws a labelled bar") {
    TextCanvas canvas(10, 1);
    gauge(canvas, {0, 0, 10, 1}, 0.5, "50%", Color::Green, Color::DarkGray);
    CHECK_EQ(canvas.line(0), "   50%");
    CHECK(canvas.style_at(0, 0).bg == Color::Green);
    CHECK(canvas.style_at(9, 0).bg == Color::DarkGray);
}

TEST("the farm screen shows plots, the expansion card and the footer") {
    if (!catalog()) return;
    App app(SessionController(catalog(), shared_factory()), headless_options());
    std::string frame = render(app);

    CHECK(contains(frame, "termfarm - WasmGameQueue TUI"));
    CHECK(contains(frame, "150c"));
    CHECK(contains(frame, "Plot #1"));
    CHECK(contains(frame, "Plot #3"));
    CHECK(contains(frame, "Empty Soil"));
    CHECK(contains(frame, "+ Buy Plot #4"));
    CHECK(contains(frame, "Welcome to TermFarm!"));
    CHECK(contains(frame, "[Space] Pause"));
    CHECK(contains(frame, "Next WASM call: 4h 00m 00s"));
}

TEST("keys drive the game: buy, plant, wait and harvest") {
    if (!catalog()) return;
    App app(SessionController(catalog(), shared_factory()), headless_options());

    press(app, "1");
    CHECK(app.selected_seed_id.has_value());
    CHECK_EQ(app.notice.title, "Action Applied");
    CHECK_EQ(app.session.current_farm.total_seeds, 1u);

    press(app, "p");
    std::string planted = render(app);
    CHECK(contains(planted, "wheat"));
    CHECK(contains(planted, "remaining"));

    press(app, "h"); // too early: a rule rejection
    CHECK_EQ(app.notice.title, "Rule Rejected (State Unchanged)");

    press(app, "w"); // +5m, enough for wheat
    CHECK(app.session.current_farm.ready_to_harvest >= 1u);
    CHECK(contains(render(app), "READY"));
    press(app, "h");
    CHECK_EQ(app.session.current_farm.total_crops, 1u);
    press(app, "s");
    CHECK_EQ(app.session.current_farm.total_crops, 0u);
}

TEST("tabs show inventory, market and queue telemetry") {
    if (!catalog()) return;
    App app(SessionController(catalog(), shared_factory()), headless_options());

    press(app, "1");
    app.handle_key({KeyCode::F2, 0});
    std::string inventory = render(app);
    CHECK(contains(inventory, "Seed Pouch (1 total)"));
    CHECK(contains(inventory, "Harvested Crops Barn"));

    app.handle_key({KeyCode::F3, 0});
    std::string market = render(app);
    CHECK(contains(market, "Rotating Seed Market"));
    CHECK(contains(market, "[R] Manual Rotate"));
    CHECK(contains(market, "[Shift+3] Buy 5"));

    app.handle_key({KeyCode::F4, 0});
    press(app, "v");
    CHECK_EQ(app.notice.title, "Server Validation Passed");
    std::string queue = render(app);
    CHECK(contains(queue, "Queue Length:"));
    CHECK(contains(queue, "Last Server Replay: \xE2\x9C\x93 PASS"));
    CHECK(contains(queue, "Recent WGQI / WGQO Queue Envelopes"));
    CHECK(contains(queue, "Domain(\"market.buy\")"));

    app.handle_key({KeyCode::Tab, 0});
    CHECK(app.active_tab == Tab::Farm);
    app.handle_key({KeyCode::BackTab, 0});
    CHECK(app.active_tab == Tab::Queue);
}

TEST("overlay, snapshot and pause keys update the notice") {
    if (!catalog()) return;
    App app(SessionController(catalog(), shared_factory()), headless_options());

    press(app, "o");
    CHECK(app.session.is_overlay_active("harvest-festival"));
    press(app, "o");
    CHECK_EQ(app.notice.title, "Live-Ops Overlays");

    press(app, "c");
    CHECK_EQ(app.notice.title, "Snapshot Created");

    press(app, " ");
    CHECK(!app.live_clock_running);
    CHECK_EQ(app.notice.title, "Live Clock Paused");
    app.on_live_tick();
    CHECK_EQ(app.session.display_tick, 0u);
    press(app, " ");
    app.on_live_tick();
    CHECK_EQ(app.session.display_tick, 1u);

    press(app, "q");
    CHECK(app.should_quit);
}

TEST("a tiny terminal gets a size hint instead of a broken layout") {
    if (!catalog()) return;
    App app(SessionController(catalog(), shared_factory()), headless_options());
    CHECK(contains(render(app, 30, 10), "Terminal too small"));
}
