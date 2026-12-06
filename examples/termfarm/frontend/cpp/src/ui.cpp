#include "ui.hpp"

#include <algorithm>
#include <format>

namespace termfarm {

namespace {

constexpr int kMinColumns = 60;
constexpr int kMinRows = 20;

Style fg(Color c) { return Style{c, Color::Default, false}; }
Style bold(Color c) { return Style{c, Color::Default, true}; }

std::string signed_percent(int p) { return p >= 0 ? std::format("+{}%", p) : std::format("{}%", p); }

std::string trim_float(double v) {
    std::string s = std::format("{:.2f}", v);
    while (!s.empty() && s.back() == '0') s.pop_back();
    if (!s.empty() && s.back() == '.') s.pop_back();
    return s;
}

std::string join_lines(const std::vector<std::string>& lines) {
    std::string out;
    for (std::size_t i = 0; i < lines.size(); ++i) {
        if (i > 0) out.push_back('\n');
        out += lines[i];
    }
    return out;
}

Rect panel(Canvas& canvas, Rect area, const std::string& title, Color border, Color title_color, int padding = 0) {
    return box(canvas, area, title, fg(border), bold(title_color), padding);
}

std::pair<Color, Color> severity_colors(NoticeSeverity severity) {
    switch (severity) {
    case NoticeSeverity::Success: return {Color::Green, Color::LightGreen};
    case NoticeSeverity::Warning: return {Color::Yellow, Color::LightYellow};
    case NoticeSeverity::Error: return {Color::Red, Color::LightRed};
    case NoticeSeverity::Info: break;
    }
    return {Color::Cyan, Color::LightCyan};
}

void draw_header(Canvas& canvas, Rect area, const App& app) {
    const FarmView& farm = app.session.current_farm;
    std::uint64_t now = app.session.display_tick;
    std::size_t ready_now = 0, growing_now = 0;
    for (const PlotView& p : farm.plots) {
        if (is_ready_at(p, now)) ++ready_now;
        if (!p.is_empty && !is_ready_at(p, now)) ++growing_now;
    }

    auto next = app.session.next_event_tick();
    std::string horizon = next ? format_duration(*next > now ? *next - now : 0) : "Quiescent";
    const char* clock_badge = app.live_clock_running ? "live 1x" : "paused";

    std::string hud = std::format("💰 {}c  ·  Plots: {} (next {}c)  ·  {} ready, {} growing", farm.coins, farm.total_plots,
                                  farm.next_plot_price, ready_now, growing_now);
    std::string clock = std::format("Clock {} [{}]  ·  Next WASM call: {}", format_duration(now), clock_badge, horizon);

    Rect inner = panel(canvas, area, "🌾 termfarm - WasmGameQueue TUI (C++ runtime + termbox2)", Color::Green, Color::LightGreen);
    print(canvas, inner, inner.x, inner.y, hud, bold(Color::LightYellow));
    print(canvas, inner, inner.x, inner.y + 1, clock, fg(Color::Yellow));

    struct TabLabel {
        Tab tab;
        std::string label;
    };
    std::vector<TabLabel> labels = {
        {Tab::Farm, "F1 🌱 Farm"},
        {Tab::Inventory, std::format("F2 🎒 Inventory ({}s/{}c)", farm.total_seeds, farm.total_crops)},
        {Tab::Market, "F3 🏪 Market"},
        {Tab::Queue, std::format("F4 📋 Queue ({})", app.session.recorded_commands().size())},
    };
    int x = inner.x;
    int y = inner.y + 2;
    for (const auto& entry : labels) {
        if (entry.tab == app.active_tab) {
            x += print(canvas, inner, x, y, "[" + entry.label + "]", Style{Color::Black, Color::LightGreen, true});
        } else {
            x += print(canvas, inner, x, y, " " + entry.label + " ", fg(Color::Gray));
        }
        x += 2;
    }
}

void draw_notice(Canvas& canvas, Rect area, const Notice& notice) {
    auto [border, color] = severity_colors(notice.severity);
    Rect inner = panel(canvas, area, notice.title, border, color);
    paragraph(canvas, inner, notice.message, fg(color));
}

void draw_plot_card(Canvas& canvas, Rect area, const PlotView& plot, std::uint64_t now, const std::optional<std::string>& selected) {
    std::string title = std::format("Plot #{}", plot.index + 1);

    if (plot.is_empty) {
        Rect inner = panel(canvas, area, title, Color::DarkGray, Color::Gray);
        std::string hint = selected ? "[P] Plant " + *selected : "Buy seeds [1/2/3]";
        print(canvas, inner, inner.x, inner.y, "Empty Soil", fg(Color::Gray));
        print(canvas, inner, inner.x, inner.y + 1, hint, fg(Color::DarkGray));
        return;
    }

    bool ready = is_ready_at(plot, now);
    Color border = ready ? Color::LightGreen : Color::Cyan;
    Color accent = ready ? Color::LightGreen : Color::LightCyan;
    Rect inner = panel(canvas, area, title, border, accent);

    print(canvas, inner, inner.x, inner.y, plot.icon.value_or("") + " " + plot.crop_id.value_or("?"), bold(Color::White));

    double progress = ready ? 1.0 : progress_at(plot, now);
    gauge(canvas, {inner.x, inner.y + 1, inner.w, 1}, progress, std::format("{:.0f}%", progress * 100.0), accent, Color::DarkGray);

    std::string status = ready ? "✓ READY - Press [H] to harvest" : "⏳ " + format_duration(remaining_at(plot, now)) + " remaining";
    print(canvas, inner, inner.x, inner.y + 2, status, fg(accent));
}

void draw_expand_card(Canvas& canvas, Rect area, const FarmView& farm) {
    Color border = farm.can_buy_plot ? Color::Yellow : Color::DarkGray;
    Color accent = farm.can_buy_plot ? Color::LightYellow : Color::Gray;
    Rect inner = panel(canvas, area, std::format("+ Buy Plot #{}", farm.total_plots + 1), border, accent);

    std::string affordability = farm.can_buy_plot
                                    ? "Affordable now!"
                                    : std::format("Need {} more coins", farm.next_plot_price > farm.coins ? farm.next_plot_price - farm.coins : 0);
    print(canvas, inner, inner.x, inner.y, std::format("Price: {} coins ({}x)", farm.next_plot_price, trim_float(farm.plot_price_growth)),
          bold(accent));
    print(canvas, inner, inner.x, inner.y + 1, affordability, fg(Color::Gray));
    print(canvas, inner, inner.x, inner.y + 2, "Press [N] to expand farm", fg(accent));
}

void draw_farm_tab(Canvas& canvas, Rect area, const App& app) {
    const FarmView& farm = app.session.current_farm;
    std::uint64_t now = app.session.display_tick;

    std::string seed_summary;
    if (farm.seeds.empty()) {
        seed_summary = "Seed Pouch: empty - press [1/2/3] or switch to Market [F3] to buy seeds.";
    } else {
        std::string stacks;
        for (const SeedStackView& s : farm.seeds) {
            if (!stacks.empty()) stacks += "   ";
            bool selected = app.selected_seed_id && *app.selected_seed_id == s.id;
            stacks += std::format("{}{} {} ({}x)", selected ? "▸ " : "", s.icon, s.id, s.amount);
        }
        seed_summary = "Selected Seed ([ / ] to cycle, [P] to plant): " + stacks;
    }

    constexpr int kColumns = 3;
    int card_count = static_cast<int>(farm.plots.size()) + 1;
    int row_count = (card_count + kColumns - 1) / kColumns;

    std::vector<int> sizes = {3};
    for (int i = 0; i < row_count; ++i) sizes.push_back(5);
    sizes.push_back(0);
    std::vector<Rect> rows = split_vertical(area, sizes);

    Rect actions = panel(canvas, rows[0], "Farm Actions", Color::Cyan, Color::LightCyan);
    paragraph(canvas, actions, seed_summary, Style{}, false);

    for (int row = 0; row < row_count; ++row) {
        std::vector<Rect> columns = split_horizontal(rows[1 + row], std::vector<int>(kColumns, 0));
        for (int c = 0; c < kColumns; ++c) {
            int index = row * kColumns + c;
            if (index < static_cast<int>(farm.plots.size())) {
                draw_plot_card(canvas, columns[c], farm.plots[index], now, app.selected_seed_id);
            } else if (index == static_cast<int>(farm.plots.size())) {
                draw_expand_card(canvas, columns[c], farm);
            }
        }
    }
}

void draw_inventory_tab(Canvas& canvas, Rect area, const App& app) {
    const FarmView& farm = app.session.current_farm;

    std::string seeds_body;
    if (farm.seeds.empty()) {
        seeds_body = "No seeds in pouch.\nSwitch to Market [F3] or press [1/2/3] to buy seeds.";
    } else {
        std::vector<std::string> lines;
        for (const SeedStackView& s : farm.seeds) {
            bool selected = app.selected_seed_id && *app.selected_seed_id == s.id;
            lines.push_back(std::format("{}{} {:>3}x  {:<14}  ([P] to plant)", selected ? "▸ " : "  ", s.icon, s.amount, s.id));
        }
        seeds_body = join_lines(lines);
    }

    std::string crops_body;
    if (farm.crops.empty()) {
        crops_body = "No harvested crops in barn.\nHarvest mature crops with [H].";
    } else {
        std::vector<std::string> lines;
        for (const CropStackView& c : farm.crops) {
            lines.push_back(std::format("  {} {:>3}x  {:<14}  {}c ea  =  {}c", c.icon, c.amount, c.id, c.unit_sell_price, c.total_sell_value));
        }
        lines.push_back("");
        lines.push_back(std::format("  Total Barn Value: {} coins  (Press [S] to sell all)", farm.total_barn_value));
        crops_body = join_lines(lines);
    }

    std::vector<Rect> halves = split_horizontal(area, {0, 0});
    Rect left = panel(canvas, halves[0], std::format("🎒 Seed Pouch ({} total)", farm.total_seeds), Color::Cyan, Color::LightCyan, 1);
    paragraph(canvas, left, seeds_body, Style{}, false);
    Rect right = panel(canvas, halves[1], std::format("🧺 Harvested Crops Barn ({} total · {}c)", farm.total_crops, farm.total_barn_value),
                       Color::Yellow, Color::LightYellow, 1);
    paragraph(canvas, right, crops_body, Style{}, false);
}

void draw_market_tab(Canvas& canvas, Rect area, const App& app) {
    const FarmView& farm = app.session.current_farm;
    std::uint64_t now = app.session.display_tick;

    std::string summary = std::format(
        "Rotates in: {} (every {} via step-next-event)  |  Trend: {}  |  Catalog: {} crops  |  [R] Manual Rotate ({}c)",
        format_duration(market_rotation_remaining_at(farm, now)), format_duration(farm.market_rotation_ticks),
        signed_percent(farm.market_trend_percent), farm.crop_catalog_size, farm.manual_rotate_cost);

    std::vector<Rect> parts = split_vertical(area, {4, 11, 0});
    Rect summary_inner = panel(canvas, parts[0], "🏪 Rotating Seed Market", Color::Magenta, Color::LightMagenta);
    paragraph(canvas, summary_inner, summary, Style{});

    if (farm.market_listings.empty()) return;
    std::vector<Rect> columns = split_horizontal(parts[1], std::vector<int>(farm.market_listings.size(), 0));
    for (std::size_t i = 0; i < farm.market_listings.size(); ++i) {
        const MarketListingView& item = farm.market_listings[i];
        std::string buy_line = item.is_modified ? std::format("Buy:  {}c (base {}c)", item.buy_price, item.base_buy_price)
                                                : std::format("Buy:  {}c", item.buy_price);
        std::string profit = item.profit_per_seed >= 0 ? std::format("+{}c", item.profit_per_seed) : std::format("{}c", item.profit_per_seed);
        bool can_buy_1 = farm.coins >= item.buy_price;
        std::uint64_t five = static_cast<std::uint64_t>(item.buy_price) * 5;
        bool can_buy_5 = farm.coins >= five;
        std::string body = std::format("{}\nSell: {}c ({}/seed)\nGrow: {}\nMod:  {}\n\n[{}] Buy 1 ({}c){}\n[Shift+{}] Buy 5 ({}c){}", buy_line,
                                       item.sell_price, profit, format_duration(item.grow_time), signed_percent(item.trend_percent), i + 1,
                                       item.buy_price, can_buy_1 ? "" : " - low coins", i + 1, five, can_buy_5 ? "" : " - low coins");
        Color border = can_buy_1 ? Color::LightCyan : Color::DarkGray;
        Rect inner = panel(canvas, columns[i], std::format("({}) {} {}", i + 1, item.icon, item.id), border, Color::White, 1);
        paragraph(canvas, inner, body, Style{}, false);
    }
}

void draw_queue_tab(Canvas& canvas, Rect area, const App& app) {
    std::vector<OverlayStatus> overlays = app.overlays();
    std::string overlays_summary;
    if (overlays.empty()) {
        overlays_summary = "None";
    } else {
        for (const OverlayStatus& o : overlays) {
            if (!overlays_summary.empty()) overlays_summary += ", ";
            overlays_summary += std::format("{} {} [{}]", o.icon, o.title, o.is_active ? "ACTIVE" : "available - press O");
        }
    }

    std::string snapshot = app.session.last_snapshot_digest ? short_hex(*app.session.last_snapshot_digest, 16) : "(none yet - press [C])";

    std::string validation = "Last Server Replay: not run yet - press [V] to run clean-room server replay validation";
    if (app.last_validation) {
        validation = std::format("Last Server Replay: {} - {}", app.last_validation->is_valid ? "✓ PASS" : "✗ FAIL", app.last_validation->summary);
    }

    std::string component = "(unbound)";
    if (const auto& info = app.session.component_info()) component = std::format("{} v{}", info->game_id, info->logic_version.to_string());

    std::string telemetry = std::format(
        "Queue Length: {} commands   |   Elapsed Ticks: {}   |   Autonomous Event Jumps: {}   |   Component: {}\n"
        "Logic SHA-256: {}   |   Transcript SHA-256: {}   |   Snapshot: {}\n"
        "Live-Ops Overlays: {}\n"
        "{}",
        app.session.recorded_commands().size(), app.session.display_tick, app.session.total_autonomous_event_steps, component,
        short_hex(app.session.logic_digest(), 16), short_hex(app.session.rolling_transcript_digest(), 16), snapshot, overlays_summary,
        validation);

    auto recent = app.recent_activity();
    std::string log;
    if (recent.empty()) {
        log = "(no queue envelopes recorded yet)";
    } else {
        std::vector<std::string> lines;
        for (const QueueActivityEntry* e : recent) {
            std::string step_badge = e->stepped_events > 0 ? std::format(" [+{} step]", e->stepped_events) : "";
            std::string next = e->next_event_tick ? std::format("next@{}", *e->next_event_tick) : "quiescent";
            lines.push_back(std::format("#{:03} @t={:>6}s {:<32}  {}{} ({}; {})", e->sequence, e->tick, e->command_summary,
                                        wgq::to_string(e->status), step_badge, e->detail, next));
        }
        log = join_lines(lines);
    }

    std::vector<Rect> parts = split_vertical(area, {9, 0});
    Rect telemetry_inner = panel(canvas, parts[0], "⚙ WasmGameQueue Telemetry ([V] Verify · [O] Overlay · [C] Snap · [X] New)", Color::Blue, Color::LightCyan);
    paragraph(canvas, telemetry_inner, telemetry, Style{});

    Rect log_inner = panel(canvas, parts[1],
                           std::format("Recent WGQI / WGQO Queue Envelopes (latest {} of {})", recent.size(), app.session.recorded_commands().size()),
                           Color::DarkGray, Color::Gray);
    paragraph(canvas, log_inner, log, fg(Color::Gray), false);
}

void draw_footer(Canvas& canvas, Rect area) {
    Style style = fg(Color::DarkGray);
    print(canvas, area, area.x, area.y,
          "[F1-F4/Tab] Tabs  [1/2/3] Buy (+Shift:x5)  [P] Plant  [H] Harvest  [S] Sell  [N] Plot  [R] Rotate", style);
    print(canvas, area, area.x, area.y + 1,
          "[Space] Pause  [M] +1m  [W] +5m  [T] +Rot  [V] Verify  [O] Overlay  [C] Snap  [X] New  [Q] Quit", style);
}

} // namespace

void draw(Canvas& canvas, const App& app) {
    fill(canvas, canvas.bounds(), Style{});
    if (canvas.width() < kMinColumns || canvas.height() < kMinRows) {
        print(canvas, canvas.bounds(), 0, 0, std::format("Terminal too small: need {}x{}, have {}x{}.", kMinColumns, kMinRows, canvas.width(), canvas.height()),
              fg(Color::Yellow));
        return;
    }

    std::vector<Rect> areas = split_vertical(canvas.bounds(), {5, 3, 0, 2});
    draw_header(canvas, areas[0], app);
    draw_notice(canvas, areas[1], app.notice);

    switch (app.active_tab) {
    case Tab::Farm: draw_farm_tab(canvas, areas[2], app); break;
    case Tab::Inventory: draw_inventory_tab(canvas, areas[2], app); break;
    case Tab::Market: draw_market_tab(canvas, areas[2], app); break;
    case Tab::Queue: draw_queue_tab(canvas, areas[2], app); break;
    }

    draw_footer(canvas, areas[3]);
}

} // namespace termfarm
