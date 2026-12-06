#pragma once

#include <optional>
#include <string>
#include <vector>

#include "controller.hpp"
#include "options.hpp"

namespace termfarm {

enum class Tab { Farm, Inventory, Market, Queue };

inline constexpr Tab kAllTabs[] = {Tab::Farm, Tab::Inventory, Tab::Market, Tab::Queue};

inline int tab_index(Tab tab) {
    for (int i = 0; i < 4; ++i) {
        if (kAllTabs[i] == tab) return i;
    }
    return 0;
}
inline Tab tab_from_index(int index) { return kAllTabs[((index % 4) + 4) % 4]; }

enum class NoticeSeverity { Info, Success, Warning, Error };

struct Notice {
    std::string title;
    std::string message;
    NoticeSeverity severity = NoticeSeverity::Info;
};

struct OverlayStatus {
    std::string id;
    std::string title;
    std::string icon;
    bool is_active = false;
};

// A key press, independent of the terminal library.
enum class KeyCode { Char, Tab, BackTab, Esc, Left, Right, F1, F2, F3, F4, CtrlC };

struct KeyEvent {
    KeyCode code = KeyCode::Char;
    char32_t ch = 0;

    static KeyEvent character(char32_t c) { return {KeyCode::Char, c}; }
};

// Reactive state of the TUI. It contains no game balance data or simulation math: every rule runs in
// the WebAssembly component behind the SessionController.
class App {
public:
    App(SessionController session, CliOptions options);

    SessionController session;
    CliOptions options;
    Tab active_tab = Tab::Farm;
    bool live_clock_running = true;
    std::optional<std::string> selected_seed_id;
    Notice notice;
    std::optional<ServerValidationReport> last_validation;
    bool should_quit = false;

    std::vector<const QueueActivityEntry*> recent_activity() const;
    std::vector<OverlayStatus> overlays() const;

    // The 1 Hz live tick. Idle seconds make zero WASM calls.
    void on_live_tick();
    void handle_key(const KeyEvent& key);

    void save_archive_quietly() const;

private:
    void initialize_session();
    void quit();
    void toggle_live_clock();
    void buy_market_slot(std::size_t slot, std::uint32_t amount);
    void plant_selected_seed();
    void cycle_selected_seed(int delta);
    void fast_forward(std::uint64_t seconds);
    void validate_on_server();
    void apply_next_overlay();
    void create_snapshot();
    void new_session();
    void apply_outcome(const ActionOutcome& outcome);
    void ensure_valid_selected_seed();
};

std::string short_hex(const wgq::Sha256Digest& digest, std::size_t length);

} // namespace termfarm
