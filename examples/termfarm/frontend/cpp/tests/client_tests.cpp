#include <cstdio>
#include <filesystem>

#include "check.hpp"
#include "controller.hpp"
#include "options.hpp"
#include "wgq/wire.hpp"

using namespace termfarm;

namespace {

// Loaded once: the artifacts are skipped (tests pass vacuously) when they have not been built.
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

std::vector<std::uint8_t> bytes(std::initializer_list<int> values) {
    return std::vector<std::uint8_t>(values.begin(), values.end());
}

// The encoded bytes of a payload (one bytes node).
std::vector<std::uint8_t> packed(const wgq::StructuredValue& value) {
    CHECK_EQ(value.nodes.size(), 1u);
    return value.nodes.at(0).scalar.bytes;
}

} // namespace

TEST("format_duration matches the other clients") {
    CHECK_EQ(format_duration(0), "0s");
    CHECK_EQ(format_duration(59), "59s");
    CHECK_EQ(format_duration(60), "1m 00s");
    CHECK_EQ(format_duration(3'725), "1h 02m 05s");
}

TEST("commands encode like the generated Rust model") {
    // A payload record without fields is the empty value.
    CHECK(Command::farm_inspect().payload().is_empty());
    CHECK(Command::farm_harvest(FarmHarvest{}).payload().is_empty());
    CHECK(Command::inventory_sell(InventorySell{}).payload().is_empty());
    CHECK_EQ(Command::farm_buy_plot().kind(), "farm.buy-plot");
    CHECK_EQ(Command::market_rotate().kind(), "market.rotate");

    Command buy = Command::market_buy(MarketBuy{"wheat", 5});
    CHECK_EQ(buy.kind(), "market.buy");
    // Payloads are tightly packed: a presence byte, then the fields in declaration order.
    CHECK(packed(buy.payload()) == bytes({0x01, 0x05, 'w', 'h', 'e', 'a', 't', 0x05}));
    CHECK(packed(Command::farm_plant(FarmPlant{"corn", std::nullopt}).payload()) == bytes({0x00, 0x04, 'c', 'o', 'r', 'n'}));
    CHECK(packed(Command::farm_plant(FarmPlant{"corn", 2}).payload()) == bytes({0x01, 0x04, 'c', 'o', 'r', 'n', 0x02}));

    InventorySell sell;
    sell.crop_id = "wheat";
    sell.amount = 3;
    CHECK(packed(Command::inventory_sell(sell).payload()) == bytes({0x03, 0x05, 'w', 'h', 'e', 'a', 't', 0x03}));

    // Commands round trip through kind + payload.
    CHECK(Command::decode(buy.kind(), buy.payload()) == buy);
    CHECK(Command::decode("farm.inspect", wgq::StructuredValue::empty()) == Command::farm_inspect());
    CHECK(Command::decode("inventory.sell", wgq::StructuredValue::empty()) == Command::inventory_sell(InventorySell{}));
    bool unknown = false;
    try {
        Command::decode("farm.nope", wgq::StructuredValue::empty());
    } catch (const ModelError&) {
        unknown = true;
    }
    CHECK(unknown);
    CHECK(buy.as_market_buy() != nullptr && buy.as_farm_plant() == nullptr);
}
TEST("farm view decoding rejects mismatching values") {
    bool threw = false;
    try {
        FarmView::decode(wgq::StructuredValue::empty());
    } catch (const ModelError&) {
        threw = true;
    }
    CHECK(threw);
}

TEST("plot projections follow the display clock") {
    PlotView plot;
    plot.is_empty = false;
    plot.planted_at = 100;
    plot.ready_at = 200;
    plot.grow_time = 100;
    CHECK(!is_ready_at(plot, 150));
    CHECK(is_ready_at(plot, 200));
    CHECK_EQ(remaining_at(plot, 150), 50u);
    CHECK_EQ(remaining_at(plot, 500), 0u);
    CHECK(progress_at(plot, 150) == 0.5);
    CHECK(progress_at(plot, 50) == 0.0);
    CHECK(progress_at(plot, 300) == 1.0);
}

TEST("cli options parse like the other TermFarm CLIs") {
    auto options = CliOptions::parse({"--new", "--seed", "42", "--paused", "--no-save", "--frame", "--size", "80x24", "--keys", "1p",
                                      "--tab", "market", "--bogus", "--seed", "oops"});
    CHECK(options.start_fresh);
    CHECK_EQ(options.initial_seed, 42u);
    CHECK(!options.enable_live_clock);
    CHECK(!options.save_file_path.has_value());
    CHECK(options.frame);
    CHECK_EQ(options.columns, 80);
    CHECK_EQ(options.rows, 24);
    CHECK_EQ(options.keys, "1p");
    CHECK_EQ(options.tab, "market");

    auto defaults = CliOptions::parse({"--save", "x.wgqi"});
    CHECK_EQ(defaults.initial_seed, kDefaultSeed);
    CHECK(defaults.enable_live_clock);
    CHECK_EQ(defaults.save_file_path->string(), "x.wgqi");
    CHECK(CliOptions::is_help_requested({"--help"}));
    CHECK(!CliOptions::is_help_requested({"--new"}));
}

TEST("session starts from the catalog bootstrap packs") {
    if (!catalog()) return;
    SessionController session(catalog(), shared_factory());
    session.start_new_session(20'261'129, "test");

    CHECK(session.sequencer_state() == wgq::SequencerState::Active);
    CHECK_EQ(session.component_info()->game_id, "termfarm");
    CHECK_EQ(session.current_farm.coins, 150u);
    CHECK_EQ(session.current_farm.total_plots, 3u);
    CHECK_EQ(session.current_farm.crop_catalog_size, 13u);
    CHECK_EQ(session.current_farm.market_listings.size(), 3u);
    CHECK_EQ(session.next_event_tick().value_or(0), 14'400u);
    CHECK_EQ(session.recorded_commands().size(), 5u); // init, logic, two packs, inspect
}

TEST("a full play cycle: buy, plant, wait, harvest, sell") {
    if (!catalog()) return;
    SessionController session(catalog(), shared_factory());
    session.start_new_session(20'261'129, "test");

    MarketListingView seed = session.current_farm.market_listings[0];
    auto bought = session.buy_seed(seed.id, 2);
    CHECK(bought.success);
    CHECK(session.current_farm.coins < 150u);
    CHECK_EQ(session.current_farm.total_seeds, 2u);

    CHECK(session.plant_seed(seed.id).success);
    CHECK(session.plant_seed(seed.id).success);
    CHECK_EQ(session.next_event_tick().value_or(0), seed.grow_time);

    // Nothing is ripe yet: a rule rejection leaves the state untouched.
    auto too_early = session.harvest();
    CHECK(!too_early.success);
    CHECK(too_early.message.find("NothingToHarvest") != std::string::npos);

    std::vector<std::string> notes;
    auto receipt = session.fast_forward(seed.grow_time, &notes);
    CHECK_EQ(receipt.scheduled_steps.size(), 1u);
    CHECK(!notes.empty());
    CHECK_EQ(session.current_farm.ready_to_harvest, 2u);

    CHECK(session.harvest().success);
    CHECK_EQ(session.current_farm.total_crops, 2u);
    std::uint32_t coins_before = session.current_farm.coins;
    CHECK(session.sell_crops().success);
    CHECK(session.current_farm.coins > coins_before);
}

TEST("idle seconds make no guest calls") {
    if (!catalog()) return;
    SessionController session(catalog(), shared_factory());
    session.start_new_session(20'261'129, "test");

    std::size_t commands = session.recorded_commands().size();
    for (int i = 0; i < 60; ++i) CHECK(session.tick_real_time(1).empty());
    CHECK_EQ(session.recorded_commands().size(), commands);
    CHECK_EQ(session.display_tick, 60u);

    // Crossing the first scheduled event costs exactly AdvanceClock + inspect.
    session.display_tick = 14'399;
    auto notes = session.tick_real_time(1);
    CHECK_EQ(session.recorded_commands().size(), commands + 2);
    CHECK(!notes.empty());
}

TEST("live-ops overlays and snapshots are recorded in the queue") {
    if (!catalog()) return;
    SessionController session(catalog(), shared_factory());
    session.start_new_session(7, "test");

    CHECK(!session.is_overlay_active("harvest-festival"));
    auto overlay = session.apply_live_ops_overlay("harvest-festival");
    CHECK(overlay.success);
    CHECK(session.is_overlay_active("harvest-festival"));
    CHECK(session.current_farm.crop_catalog_size > 13u);
    CHECK(!session.apply_live_ops_overlay("no-such-overlay").success);

    auto digest = session.create_checkpoint_snapshot();
    CHECK(digest.is_ok());
    CHECK(session.last_snapshot_digest == digest.value());
}

TEST("server validation replays the recorded queue bit for bit") {
    if (!catalog()) return;
    SessionController session(catalog(), shared_factory());
    session.start_new_session(20'261'129, "test");
    MarketListingView seed = session.current_farm.market_listings[0];
    session.buy_seed(seed.id, 1);
    session.plant_seed(seed.id);
    session.fast_forward(100'000);
    session.harvest();
    session.sell_crops();

    auto report = session.validate_session_on_authoritative_server();
    CHECK(report.is_ok());
    CHECK(report.value().is_valid);
    CHECK_EQ(report.value().client_transcript_digest, report.value().server_transcript_digest);
    CHECK_EQ(report.value().commands_replayed, session.recorded_commands().size());
    CHECK(report.value().summary.rfind("VERIFIED", 0) == 0);
}

TEST("portable archives restore the session and upgrade older logic") {
    if (!catalog()) return;
    SessionController original(catalog(), shared_factory());
    original.start_new_session(99, "test");
    MarketListingView seed = original.current_farm.market_listings[0];
    original.buy_seed(seed.id, 2);
    original.plant_seed(seed.id);
    original.fast_forward(50'000);
    original.apply_live_ops_overlay("harvest-festival");
    original.create_checkpoint_snapshot();

    std::vector<std::uint8_t> archive = original.export_portable_replay_archive();

    SessionController restored(catalog(), shared_factory());
    CHECK(!restored.load_portable_replay_archive(archive).has_value());
    // The replayed responses are identical; loading appends one inspect to refresh the view.
    CHECK_EQ(restored.recorded_commands().size(), original.recorded_commands().size() + 1);
    CHECK(std::equal(original.recorded_responses().begin(), original.recorded_responses().end(), restored.recorded_responses().begin()));
    CHECK_EQ(restored.current_farm.coins, original.current_farm.coins);
    CHECK(restored.is_overlay_active("harvest-festival"));
    CHECK_EQ(restored.display_tick, original.display_tick);
    CHECK(restored.validate_session_on_authoritative_server().value().is_valid);

    // Garbage is reported, not fatal.
    auto error = restored.load_portable_replay_archive(std::vector<std::uint8_t>{1, 2, 3});
    CHECK(error.has_value());
}
