#include <cstdio>
#include <filesystem>
#include <fstream>
#include <string>

#include "check.hpp"
#include "wgq/artifacts.hpp"
#include "wgq/sequencer.hpp"
#include "wgq/wasmtime_sandbox.hpp"
#include "wgq/wire.hpp"

using namespace wgq;

// End-to-end tests of the C++ runtime hosting the real TermFarm game logic component. They are
// skipped when the artifacts are not present.

namespace {

std::optional<ArtifactCatalog> load_catalog() {
    std::filesystem::path dir = WGQ_TERMFARM_ARTIFACTS;
    if (!std::filesystem::exists(dir / "catalog.json")) {
        std::printf("       (skipped: no TermFarm artifacts in %s)\n", dir.string().c_str());
        return std::nullopt;
    }
    return ArtifactCatalog::load_from_directory(dir);
}

struct Harness {
    ArtifactCatalog catalog;
    std::shared_ptr<GameComponentSandboxFactory> factory;
    std::vector<CommandEnvelope> commands;
    std::vector<ResponseEnvelope> responses;
    QueueSequencer sequencer;

    explicit Harness(ArtifactCatalog c, std::shared_ptr<GameComponentSandboxFactory> shared_factory = nullptr)
        : catalog(std::move(c)),
          factory(shared_factory ? std::move(shared_factory) : std::make_shared<WasmtimeComponentSandboxFactory>()),
          sequencer(catalog.create_artifact_store(true, true), factory, QueueSequencerOptions{true, true}) {}

    const ResponseEnvelope& send(std::uint64_t tick, QueueCommandPayload payload) {
        CommandEnvelope env{sequencer.expected_sequence(), tick, std::move(payload)};
        responses.push_back(sequencer.process_command(env));
        if (responses.back().status != OutcomeStatus::Applied && responses.back().status != OutcomeStatus::DomainRejected) {
            if (auto* trap = std::get_if<TrapFaultPayload>(&responses.back().payload)) {
                std::printf("       trap: %s\n", std::string(to_string(trap->trap_code)).c_str());
            }
            if (auto* fault = std::get_if<LifecycleFaultPayload>(&responses.back().payload)) {
                std::printf("       fault: %s: %s\n", fault->failure.code.c_str(), fault->failure.message.c_str());
            }
        }
        commands.push_back(std::move(env));
        return responses.back();
    }

    void bootstrap(std::uint64_t seed, ExecutionProfile profile = {}) {
        CHECK(send(0, InitSessionCmd{"test-session", seed, profile, StructuredValue::empty()}).status ==
              OutcomeStatus::Applied);
        CHECK(send(0, LoadLogicCmd{catalog.logic.digest}).status == OutcomeStatus::Applied);
        for (auto& cmd : catalog.create_bootstrap_static_data_commands()) {
            CHECK(send(0, cmd).status == OutcomeStatus::Applied);
        }
    }

    const ResponseEnvelope& domain(std::uint64_t tick, const std::string& kind, StructuredValue payload = {}) {
        return send(tick, DomainCmd{std::string("farmer"), kind, std::move(payload)});
    }
};

const StructuredValue& view_of(const ResponseEnvelope& r) {
    return std::get<DomainAppliedPayload>(r.payload).response;
}

std::string first_listing_id(const StructuredValue& view) {
    auto listings = view.get_field(0, "market_listings");
    CHECK(listings.has_value());
    const auto* items = view.seq_at(*listings);
    CHECK(items && !items->empty());
    return std::string(view.get_str((*items)[0], "id").value_or(""));
}

StructuredValue buy_payload(const std::string& seed_id, std::uint32_t amount) {
    return ValueTree::mapping({{"seed_id", ValueTree::string(seed_id)}, {"amount", ValueTree::u32(amount)}}).build();
}

StructuredValue plant_payload(const std::string& seed_id) {
    return ValueTree::mapping({{"seed_id", ValueTree::string(seed_id)}}).build();
}

} // namespace

TEST("termfarm catalog loads and verifies its digests") {
    auto catalog = load_catalog();
    if (!catalog) return;
    CHECK_EQ(catalog->game_id, "termfarm");
    CHECK_EQ(catalog->bootstrap_packs.size(), 2u);
    CHECK_EQ(catalog->live_ops_overlays.size(), 1u);
    CHECK(catalog->find_overlay_by_id("harvest-festival") != nullptr);
    CHECK_EQ(catalog->find_overlay_by_id("harvest-festival")->metadata_or("title", ""), "Harvest Festival");
}

TEST("termfarm session runs on the wasmtime sandbox and replays bit for bit") {
    auto catalog = load_catalog();
    if (!catalog) return;

    Harness live(*catalog);
    live.bootstrap(20'261'129);
    CHECK(live.sequencer.state() == SequencerState::Active);
    CHECK_EQ(live.sequencer.active_component_descriptor()->game_id, "termfarm");
    CHECK_EQ(live.sequencer.active_static_data_namespaces().size(), 2u);

    const ResponseEnvelope& inspected = live.domain(0, "farm.inspect");
    CHECK(inspected.status == OutcomeStatus::Applied);
    std::uint32_t starting_coins = view_of(inspected).get_u32(0, "coins").value_or(0);
    CHECK(starting_coins > 0);
    CHECK(inspected.next_event_tick.has_value()); // the market rotation is scheduled

    std::string seed = first_listing_id(view_of(inspected));
    CHECK(!seed.empty());
    const ResponseEnvelope& bought = live.domain(1, "market.buy", buy_payload(seed, 2));
    CHECK(bought.status == OutcomeStatus::Applied);
    CHECK(view_of(bought).get_u32(0, "coins").value_or(starting_coins) < starting_coins);

    const ResponseEnvelope& planted = live.domain(2, "farm.plant", plant_payload(seed));
    CHECK(planted.status == OutcomeStatus::Applied);

    // A long idle span is crossed in a handful of events, not one step per tick.
    const ResponseEnvelope& advanced = live.send(200'000, AdvanceClockCmd{});
    CHECK(advanced.status == OutcomeStatus::Applied);
    CHECK(!advanced.scheduled_steps.empty());
    CHECK(advanced.scheduled_steps.size() < 100);

    const ResponseEnvelope& harvested = live.domain(200'000, "farm.harvest");
    CHECK(harvested.status == OutcomeStatus::Applied);
    CHECK(view_of(harvested).get_u32(0, "total_crops").value_or(0) > 0);

    const ResponseEnvelope& sold = live.domain(200'001, "inventory.sell");
    CHECK(sold.status == OutcomeStatus::Applied);

    const ResponseEnvelope& rejected = live.domain(200'002, "market.buy", buy_payload(seed, 1'000'000));
    CHECK(rejected.status == OutcomeStatus::DomainRejected);
    CHECK(!std::get<DomainRejectedPayload>(rejected.payload).rejection.code.empty());

    const ResponseEnvelope& overlay =
        live.send(200'003, catalog->find_overlay_by_id("harvest-festival")->to_load_command());
    CHECK(overlay.status == OutcomeStatus::Applied);

    const ResponseEnvelope& snapshot = live.send(200'004, CreateSnapshotCmd{});
    CHECK(snapshot.status == OutcomeStatus::Applied);
    CHECK(std::get<ControlAckPayload>(snapshot.payload).snapshot_digest.has_value());

    // An independent sequencer fed the encoded queue reproduces every response and the transcript.
    auto upload = WireCodec::encode_command_queue(live.commands);
    auto decoded = WireCodec::decode_command_queue(upload, 65'536);
    QueueSequencer server(catalog->create_artifact_store(true, true), std::make_shared<WasmtimeComponentSandboxFactory>(),
                          QueueSequencerOptions{true, true});
    auto server_responses = server.process_queue(decoded.commands);
    CHECK(server_responses == live.responses);
    CHECK_EQ(server.rolling_transcript_digest(), live.sequencer.rolling_transcript_digest());
    CHECK(server.state() == SequencerState::Active);
}

TEST("termfarm sessions are deterministic per seed and differ across seeds") {
    auto catalog = load_catalog();
    if (!catalog) return;
    auto factory = std::make_shared<WasmtimeComponentSandboxFactory>();

    auto run = [&](std::uint64_t seed) {
        Harness h(*catalog, factory);
        h.bootstrap(seed);
        h.domain(0, "farm.inspect");
        h.send(100'000, AdvanceClockCmd{});
        return h.sequencer.rolling_transcript_digest();
    };
    CHECK_EQ(run(7), run(7));
    CHECK(!(run(7) == run(8)));
}

TEST("termfarm sequencer faults on a sequence gap and stays faulted") {
    auto catalog = load_catalog();
    if (!catalog) return;
    Harness h(*catalog);
    h.bootstrap(1);
    CommandEnvelope gap{h.sequencer.expected_sequence() + 5, 0, AdvanceClockCmd{}};
    ResponseEnvelope r = h.sequencer.process_command(gap);
    CHECK(r.status == OutcomeStatus::LifecycleFault);
    CHECK_EQ(std::get<LifecycleFaultPayload>(r.payload).failure.code, "InvalidSequenceNumber");
    CHECK(h.sequencer.state() == SequencerState::Faulted);
}

TEST("termfarm session restores from a snapshot and continues identically") {
    auto catalog = load_catalog();
    if (!catalog) return;
    auto factory = std::make_shared<WasmtimeComponentSandboxFactory>();

    Harness live(*catalog, factory);
    live.bootstrap(99);
    const ResponseEnvelope& inspected = live.domain(0, "farm.inspect");
    std::string seed = first_listing_id(view_of(inspected));
    live.domain(1, "market.buy", buy_payload(seed, 1));
    live.domain(2, "farm.plant", plant_payload(seed));

    // Capture a checkpoint without processing a command, then keep playing on both sides.
    auto checkpoint = live.sequencer.capture_snapshot();
    CHECK(checkpoint.is_ok());
    SnapshotEnvelope snapshot = checkpoint.value();
    CHECK(WireCodec::decode_snapshot(WireCodec::encode_snapshot(snapshot)) == snapshot);

    QueueSequencer resumed(catalog->create_artifact_store(true, true), factory, QueueSequencerOptions{true, true});
    auto resumed_digest = resumed.resume_from_snapshot(snapshot);
    CHECK(resumed_digest.is_ok());
    CHECK_EQ(resumed_digest.value(), snapshot.guest_snapshot.state_digest);
    CHECK(resumed.state() == SequencerState::Active);
    CHECK_EQ(resumed.expected_sequence(), live.sequencer.expected_sequence());

    CommandEnvelope advance{live.sequencer.expected_sequence(), 90'000, AdvanceClockCmd{}};
    ResponseEnvelope from_live = live.sequencer.process_command(advance);
    ResponseEnvelope from_resumed = resumed.process_command(advance);
    CHECK(from_live == from_resumed);
    CHECK_EQ(live.sequencer.rolling_transcript_digest(), resumed.rolling_transcript_digest());
}

// Transcript and state digests recorded from the Rust runtime (wasmtime) running the same script
// (the `golden` example of examples/termfarm/frontend/rust/crates/client). Equal values prove the C++ host
// lowers, lifts and hashes exactly like the Rust host.
void check_golden_transcript(std::shared_ptr<GameComponentSandboxFactory> factory) {
    auto catalog = load_catalog();
    if (!catalog) return;

    Harness h(*catalog, std::move(factory));
    CHECK(h.send(0, InitSessionCmd{"golden", 20'261'129, ExecutionProfile{}, StructuredValue::empty()}).status ==
          OutcomeStatus::Applied);
    CHECK_EQ(h.responses[0].rolling_transcript_digest.to_hex(),
             "355bb18d77298a7339ea422409be8cbc51b44b13d2168d6193dae81f3d1e2898");
    h.send(0, LoadLogicCmd{catalog->logic.digest});
    for (auto& cmd : catalog->create_bootstrap_static_data_commands()) h.send(0, cmd);

    const ResponseEnvelope& inspected = h.domain(0, "farm.inspect");
    CHECK_EQ(view_of(inspected).get_u32(0, "coins").value_or(0), 150u);
    CHECK_EQ(view_of(inspected).get_u32(0, "total_plots").value_or(0), 3u);
    CHECK_EQ(view_of(inspected).get_u32(0, "crop_catalog_size").value_or(0), 13u);
    CHECK_EQ(inspected.next_event_tick.value_or(0), 14'400u);
    CHECK_EQ(inspected.post_state_digest->to_hex(), "639ecef63173430824e90e46bf47e7643492b3025c2a7c75781b0adde270bf03");

    std::string seed = first_listing_id(view_of(inspected));
    CHECK_EQ(seed, "wheat");
    h.domain(1, "market.buy", buy_payload(seed, 2));
    h.domain(2, "farm.plant", plant_payload(seed));
    const ResponseEnvelope& advanced = h.send(200'000, AdvanceClockCmd{});
    CHECK_EQ(advanced.post_state_digest->to_hex(), "33368063fed8479175c927b5130ae875fcf93f7987025e6f54adb52da9bf7386");
    h.domain(200'000, "farm.harvest");
    h.domain(200'001, "inventory.sell");
    h.send(200'003, catalog->find_overlay_by_id("harvest-festival")->to_load_command());
    h.send(200'004, CreateSnapshotCmd{});

    CHECK_EQ(h.responses.back().post_state_digest->to_hex(),
             "51703d3623bff732a56c97519b92c0676929ff9d69ddeae7e9f7e8e3dca93939");
    CHECK_EQ(h.sequencer.rolling_transcript_digest().to_hex(),
             "997dedd0552b0151b8a0e1a792a4e2a1f6cce639674d98a8cb26db5456b303c2");
}

TEST("termfarm transcript matches the Rust runtime (native component sandbox)") {
    check_golden_transcript(std::make_shared<WasmtimeComponentSandboxFactory>());
}

TEST("termfarm transcript matches the Rust runtime (core module sandbox)") {
    check_golden_transcript(std::make_shared<WasmtimeCoreModuleSandboxFactory>());
}

// termfarm2 has the same game with C# logic compiled by NativeAOT-LLVM into a component with several
// core modules. Only the native component sandbox can host it.
TEST("termfarm2, a multi-module component, runs on the native component sandbox only") {
    std::filesystem::path dir = std::filesystem::path(WGQ_TERMFARM_ARTIFACTS).parent_path().parent_path() / "termfarm2" / "artifacts";
    if (!std::filesystem::exists(dir / "catalog.json")) {
        std::printf("       (skipped: no TermFarm2 artifacts in %s)\n", dir.string().c_str());
        return;
    }
    ArtifactCatalog catalog = ArtifactCatalog::load_from_directory(dir);

    {
        Harness h(catalog, std::make_shared<WasmtimeComponentSandboxFactory>());
        ExecutionProfile profile;
        profile.fuel_per_call = 200'000'000; // the NativeAOT runtime initializes inside the first call
        h.bootstrap(20'261'129, profile);
        CHECK(h.sequencer.state() == SequencerState::Active);
        const ResponseEnvelope& inspected = h.domain(0, "farm.inspect");
        CHECK(inspected.status == OutcomeStatus::Applied);
        CHECK_EQ(view_of(inspected).get_u32(0, "coins").value_or(0), 150u);
        CHECK_EQ(view_of(inspected).get_u32(0, "total_plots").value_or(0), 3u);
        h.send(100'000, AdvanceClockCmd{});
        CHECK(h.sequencer.state() == SequencerState::Active);
    }
    {
        auto result = WasmtimeCoreModuleSandboxFactory().create_instance(*catalog.logic.wasm_bytes, ExecutionProfile{});
        CHECK(result.is_err());
        CHECK_EQ(result.error().code, "ComponentInstantiationFailed");
    }
}