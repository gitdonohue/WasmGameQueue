#pragma once

// TermFarm game data. The typed codecs (records, the `command` and `event` variants, the `farm-view`
// response) are generated from examples/termfarm/model/termfarm.wit by tools/wit-model-gen into
// model.generated.hpp; this header adds the client-side helpers the generator does not know about,
// the equivalent of the Rust client's models.rs.

#include <cstdint>
#include <string>

#include "model.generated.hpp"

namespace termfarm {

using model::Command;
using model::CropStackView;
using model::Event;
using model::FarmHarvest;
using model::FarmPlant;
using model::FarmView;
using model::InventorySell;
using model::MarketBuy;
using model::MarketListingView;
using model::ModelError;
using model::PlotView;
using model::SeedStackView;

// Idle-frame projections: the display clock moves between scheduled events without any WASM call.
bool is_ready_at(const PlotView& plot, std::uint64_t display_tick);
std::uint64_t remaining_at(const PlotView& plot, std::uint64_t display_tick);
double progress_at(const PlotView& plot, std::uint64_t display_tick);

std::uint64_t market_rotation_remaining_at(const FarmView& farm, std::uint64_t display_tick);

// "1h 05m 09s", "5m 09s" or "9s".
std::string format_duration(std::uint64_t seconds);

} // namespace termfarm