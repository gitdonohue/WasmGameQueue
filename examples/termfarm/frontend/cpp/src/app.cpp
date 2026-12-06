#include "app.hpp"

#include <chrono>
#include <format>
#include <fstream>

namespace termfarm {

using namespace wgq;

namespace {

std::string join(const std::vector<std::string>& parts, const std::string& separator) {
    std::string out;
    for (std::size_t i = 0; i < parts.size(); ++i) {
        if (i > 0) out += separator;
        out += parts[i];
    }
    return out;
}

constexpr const char* kSessionId = "termfarm-offline-01";

} // namespace

std::string short_hex(const Sha256Digest& digest, std::size_t length) { return digest.short_hex(length); }

App::App(SessionController controller, CliOptions opts)
    : session(std::move(controller)), options(std::move(opts)), live_clock_running(options.enable_live_clock) {
    notice = {"Starting", "Loading WASM game component and static data packs...", NoticeSeverity::Info};
    initialize_session();
    ensure_valid_selected_seed();
}

void App::initialize_session() {
    if (!options.start_fresh && options.save_file_path) {
        std::error_code ec;
        if (std::filesystem::is_regular_file(*options.save_file_path, ec)) {
            std::ifstream in(*options.save_file_path, std::ios::binary);
            std::vector<std::uint8_t> bytes((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
            std::optional<std::string> error;
            if (!in && !in.eof()) {
                error = "could not read the save file";
            } else {
                error = session.load_portable_replay_archive(bytes);
            }
            if (!error) {
                notice = {"Session Restored",
                          std::format("Replayed saved command queue ({} commands).", session.recorded_commands().size()),
                          NoticeSeverity::Success};
            } else {
                session.start_new_session(options.initial_seed, kSessionId);
                save_archive_quietly();
                notice = {"Started Fresh Session",
                          std::format("Could not replay prior save ({}); started a fresh farm.", *error),
                          NoticeSeverity::Warning};
            }
            return;
        }
    }

    session.start_new_session(options.initial_seed, kSessionId);
    notice = {"Welcome to TermFarm!",
              "Buy seeds [1/2/3], plant [P], harvest [H], sell [S], warp time [W/T], or verify queue [V].",
              NoticeSeverity::Info};
}

std::vector<const QueueActivityEntry*> App::recent_activity() const {
    std::vector<const QueueActivityEntry*> out;
    const auto& log = session.activity_log();
    for (auto it = log.rbegin(); it != log.rend() && out.size() < 12; ++it) out.push_back(&*it);
    return out;
}

std::vector<OverlayStatus> App::overlays() const {
    std::vector<OverlayStatus> out;
    for (auto& overlay : session.catalog().live_ops_overlays()) {
        out.push_back({overlay.id, overlay.title, overlay.icon, session.is_overlay_active(overlay.id)});
    }
    return out;
}

void App::on_live_tick() {
    if (!live_clock_running) return;
    auto notes = session.tick_real_time(1);
    if (!notes.empty()) {
        notice = {"Autonomous Event", join(notes, "    "), NoticeSeverity::Info};
        save_archive_quietly();
    }
    ensure_valid_selected_seed();
}

void App::handle_key(const KeyEvent& key) {
    switch (key.code) {
    case KeyCode::CtrlC:
    case KeyCode::Esc: quit(); break;
    case KeyCode::Tab: active_tab = tab_from_index(tab_index(active_tab) + 1); break;
    case KeyCode::BackTab: active_tab = tab_from_index(tab_index(active_tab) + 3); break;
    case KeyCode::F1: active_tab = Tab::Farm; break;
    case KeyCode::F2: active_tab = Tab::Inventory; break;
    case KeyCode::F3: active_tab = Tab::Market; break;
    case KeyCode::F4: active_tab = Tab::Queue; break;
    case KeyCode::Left: cycle_selected_seed(-1); break;
    case KeyCode::Right: cycle_selected_seed(1); break;
    case KeyCode::Char:
        switch (key.ch) {
        case U'q':
        case U'Q': quit(); break;
        case U'1': buy_market_slot(0, 1); break;
        case U'2': buy_market_slot(1, 1); break;
        case U'3': buy_market_slot(2, 1); break;
        case U'!': buy_market_slot(0, 5); break;
        case U'@': buy_market_slot(1, 5); break;
        case U'#': buy_market_slot(2, 5); break;
        case U'[': cycle_selected_seed(-1); break;
        case U']': cycle_selected_seed(1); break;
        case U'p':
        case U'P': plant_selected_seed(); break;
        case U'h':
        case U'H': apply_outcome(session.harvest()); break;
        case U's':
        case U'S': apply_outcome(session.sell_crops()); break;
        case U'n':
        case U'N': apply_outcome(session.buy_plot()); break;
        case U'r':
        case U'R': apply_outcome(session.rotate_market_now()); break;
        case U' ': toggle_live_clock(); break;
        case U'm':
        case U'M': fast_forward(60); break;
        case U'w':
        case U'W':
        case U'+': fast_forward(300); break;
        case U't':
        case U'T': fast_forward(std::max<std::uint64_t>(1, session.current_farm.market_rotation_ticks)); break;
        case U'v':
        case U'V': validate_on_server(); break;
        case U'o':
        case U'O': apply_next_overlay(); break;
        case U'c':
        case U'C': create_snapshot(); break;
        case U'x':
        case U'X': new_session(); break;
        default: break;
        }
        break;
    }
    ensure_valid_selected_seed();
}

void App::quit() {
    save_archive_quietly();
    should_quit = true;
}

void App::toggle_live_clock() {
    live_clock_running = !live_clock_running;
    notice = live_clock_running
                 ? Notice{"Live Clock Resumed", "Advancing 1 tick/sec (0 WASM calls on idle seconds).", NoticeSeverity::Info}
                 : Notice{"Live Clock Paused", "Use [W] +5m or [T] +Rotation to fast-forward.", NoticeSeverity::Info};
}

void App::buy_market_slot(std::size_t slot, std::uint32_t amount) {
    const auto& listings = session.current_farm.market_listings;
    if (slot >= listings.size()) {
        notice = {"Market Empty", std::format("No seed in market slot #{}.", slot + 1), NoticeSeverity::Warning};
        return;
    }
    std::string seed_id = listings[slot].id;
    ActionOutcome outcome = session.buy_seed(seed_id, amount);
    if (outcome.success) selected_seed_id = seed_id;
    apply_outcome(outcome);
}

void App::plant_selected_seed() {
    ensure_valid_selected_seed();
    if (!selected_seed_id) {
        notice = {"No Seeds Owned", "Buy seeds from the Market [1/2/3] before planting.", NoticeSeverity::Warning};
        return;
    }
    apply_outcome(session.plant_seed(*selected_seed_id));
}

void App::cycle_selected_seed(int delta) {
    const auto& seeds = session.current_farm.seeds;
    if (seeds.empty()) {
        selected_seed_id = std::nullopt;
        return;
    }
    int current = -1;
    for (std::size_t i = 0; i < seeds.size(); ++i) {
        if (selected_seed_id && seeds[i].id == *selected_seed_id) current = static_cast<int>(i);
    }
    int count = static_cast<int>(seeds.size());
    int next = current < 0 ? 0 : (((current + delta) % count) + count) % count;
    const SeedStackView& seed = seeds[next];
    notice = {"Selected Seed", std::format("{} {} ({}x owned)", seed.icon, seed.id, seed.amount), NoticeSeverity::Info};
    selected_seed_id = seed.id;
}

void App::fast_forward(std::uint64_t seconds) {
    std::vector<std::string> notes;
    ResponseEnvelope receipt = session.fast_forward(seconds, &notes);
    std::size_t steps = receipt.scheduled_steps.size();
    std::string message = notes.empty()
                              ? std::format("Skipped {} idle ticks in {} WASM step(s).", seconds, steps)
                              : std::format("{} ({} WASM step(s) for {} ticks)", join(notes, "    "), steps, seconds);
    notice = {std::format("Fast-Forwarded +{}", format_duration(seconds)), message, NoticeSeverity::Info};
    save_archive_quietly();
}

void App::validate_on_server() {
    auto report = session.validate_session_on_authoritative_server();
    if (report.is_ok()) {
        bool valid = report.value().is_valid;
        notice = {valid ? "Server Validation Passed" : "Server Validation Failed", report.value().summary,
                  valid ? NoticeSeverity::Success : NoticeSeverity::Error};
        last_validation = std::move(report.value());
    } else {
        notice = {"Server Validation Failed", report.error(), NoticeSeverity::Error};
    }
}

void App::apply_next_overlay() {
    for (const OverlayStatus& overlay : overlays()) {
        if (!overlay.is_active) {
            apply_outcome(session.apply_live_ops_overlay(overlay.id));
            return;
        }
    }
    notice = {"Live-Ops Overlays", "All catalog live-ops overlays are already active.", NoticeSeverity::Info};
}

void App::create_snapshot() {
    auto digest = session.create_checkpoint_snapshot();
    if (digest.is_ok()) {
        save_archive_quietly();
        notice = {"Snapshot Created", std::format("WGQS state snapshot {}… committed to queue.", short_hex(digest.value(), 16)),
                  NoticeSeverity::Success};
    } else {
        notice = {"Snapshot Failed", digest.error(), NoticeSeverity::Error};
    }
}

void App::new_session() {
    auto nanos = std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::system_clock::now().time_since_epoch()).count();
    session.start_new_session(std::max<std::uint64_t>(1, static_cast<std::uint64_t>(nanos)), kSessionId);
    last_validation = std::nullopt;
    save_archive_quietly();
    const FarmView& farm = session.current_farm;
    notice = {"New Farm Initialized",
              std::format("Bootstrapped fresh session with {} coins and {} plots.", farm.coins, farm.total_plots),
              NoticeSeverity::Info};
}

void App::apply_outcome(const ActionOutcome& outcome) {
    notice = {outcome.success ? "Action Applied" : "Rule Rejected (State Unchanged)", outcome.message,
              outcome.success ? NoticeSeverity::Success : NoticeSeverity::Warning};
    save_archive_quietly();
}

void App::ensure_valid_selected_seed() {
    const auto& seeds = session.current_farm.seeds;
    bool valid = false;
    if (selected_seed_id) {
        for (const auto& seed : seeds) valid = valid || seed.id == *selected_seed_id;
    }
    if (!valid) selected_seed_id = seeds.empty() ? std::nullopt : std::optional<std::string>(seeds.front().id);
}

void App::save_archive_quietly() const {
    if (!options.save_file_path) return;
    std::error_code ec;
    if (options.save_file_path->has_parent_path()) std::filesystem::create_directories(options.save_file_path->parent_path(), ec);
    std::vector<std::uint8_t> bytes = session.export_portable_replay_archive();
    std::ofstream out(*options.save_file_path, std::ios::binary | std::ios::trunc);
    if (out) out.write(reinterpret_cast<const char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
}

} // namespace termfarm
