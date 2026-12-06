#include "model.hpp"

#include <algorithm>
#include <format>

namespace termfarm {

bool is_ready_at(const PlotView& plot, std::uint64_t display_tick) {
    return !plot.is_empty && (plot.is_ready || display_tick >= plot.ready_at.value_or(0));
}

std::uint64_t remaining_at(const PlotView& plot, std::uint64_t display_tick) {
    std::uint64_t ready = plot.ready_at.value_or(0);
    return (plot.is_empty || display_tick >= ready) ? 0 : ready - display_tick;
}

double progress_at(const PlotView& plot, std::uint64_t display_tick) {
    if (plot.is_empty) return 0.0;
    std::uint64_t planted = plot.planted_at.value_or(0);
    std::uint64_t grow = plot.grow_time.value_or(0);
    if (grow == 0 || display_tick >= plot.ready_at.value_or(0)) return 1.0;
    if (display_tick <= planted) return 0.0;
    return std::clamp(static_cast<double>(display_tick - planted) / static_cast<double>(grow), 0.0, 1.0);
}

std::uint64_t market_rotation_remaining_at(const FarmView& farm, std::uint64_t display_tick) {
    return farm.next_market_rotation_tick > display_tick ? farm.next_market_rotation_tick - display_tick : 0;
}

std::string format_duration(std::uint64_t seconds) {
    std::uint64_t hours = seconds / 3600;
    std::uint64_t minutes = (seconds % 3600) / 60;
    std::uint64_t secs = seconds % 60;
    if (hours > 0) return std::format("{}h {:02}m {:02}s", hours, minutes, secs);
    if (minutes > 0) return std::format("{}m {:02}s", minutes, secs);
    return std::format("{}s", secs);
}

} // namespace termfarm