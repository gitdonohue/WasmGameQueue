#include "controller.hpp"

#include <algorithm>
#include <cstdlib>
#include <format>

#include "wgq/wasmtime_sandbox.hpp"
#include "wgq/wire.hpp"

#ifndef TERMFARM_SOURCE_ARTIFACTS
#define TERMFARM_SOURCE_ARTIFACTS ""
#endif

namespace termfarm {

using namespace wgq;

// --- Catalog -------------------------------------------------------------------------------------

TermFarmCatalog TermFarmCatalog::load(const std::filesystem::path& artifacts_dir) {
    TermFarmCatalog catalog;
    try {
        catalog.inner_ = ArtifactCatalog::load_from_directory(artifacts_dir);
    } catch (const CatalogError& e) {
        throw CatalogError(std::format("Failed to load artifact catalog from '{}': {}", artifacts_dir.string(), e.what()));
    }
    catalog.artifacts_dir_ = artifacts_dir;
    return catalog;
}

std::filesystem::path TermFarmCatalog::default_artifacts_dir(const std::filesystem::path& executable) {
    namespace fs = std::filesystem;
    if (const char* dir = std::getenv(kArtifactsEnv); dir && *dir) return fs::path(dir);

    std::vector<fs::path> candidates;
    auto add_ancestors = [&](fs::path start) {
        for (fs::path p = std::move(start); !p.empty(); p = p.parent_path()) {
            candidates.push_back(p / "artifacts");
            candidates.push_back(p / "examples" / "termfarm" / "artifacts");
            if (p == p.parent_path()) break;
        }
    };
    std::error_code ec;
    if (!executable.empty()) {
        fs::path absolute = fs::absolute(executable, ec);
        if (!ec) add_ancestors(absolute.parent_path());
    }
    fs::path cwd = fs::current_path(ec);
    if (!ec) add_ancestors(cwd);
    if (std::string_view(TERMFARM_SOURCE_ARTIFACTS).size() > 0) candidates.push_back(fs::path(TERMFARM_SOURCE_ARTIFACTS));

    for (const fs::path& candidate : candidates) {
        if (fs::is_regular_file(candidate / ArtifactCatalog::kDefaultManifestFile, ec)) return candidate;
    }
    return fs::path("artifacts");
}

StaticDataPackArtifact TermFarmCatalog::describe(const CatalogStaticDataPack& pack) {
    return {pack.id, pack.metadata_or("title", pack.id), pack.metadata_or("icon", ""),
            pack.metadata_or("appliedMessage", std::format("Applied static data pack '{}'.", pack.id)), pack.digest};
}

std::vector<StaticDataPackArtifact> TermFarmCatalog::live_ops_overlays() const {
    std::vector<StaticDataPackArtifact> out;
    for (const auto& pack : inner_.live_ops_overlays) out.push_back(describe(pack));
    return out;
}

ExecutionProfile execution_profile() { return ExecutionProfile{}; }

// --- Descriptions --------------------------------------------------------------------------------

std::string describe_command(const QueueCommandPayload& command) {
    struct Visitor {
        std::string operator()(const InitSessionCmd& c) const {
            return std::format("InitSession(\"{}\", seed={})", c.session_id, c.initial_seed);
        }
        std::string operator()(const LoadLogicCmd& c) const { return std::format("LoadLogic({}…)", c.logic_digest.short_hex(10)); }
        std::string operator()(const LoadStaticDataCmd& c) const {
            return std::format("LoadStaticData(\"{}\", {})", c.ns, c.mode == DataLoadMode::Overlay ? "Overlay" : "ReplaceAll");
        }
        std::string operator()(const RemoveStaticDataCmd& c) const { return std::format("RemoveStaticData(\"{}\")", c.ns); }
        std::string operator()(const DomainCmd& c) const { return std::format("Domain(\"{}\")", c.command_kind); }
        std::string operator()(const AdvanceClockCmd&) const { return "AdvanceClock"; }
        std::string operator()(const UpgradeLogicCmd& c) const {
            return std::format("UpgradeLogic({}…)", c.target_logic_digest.short_hex(10));
        }
        std::string operator()(const CreateSnapshotCmd&) const { return "CreateSnapshot"; }
        std::string operator()(const RestoreSnapshotCmd& c) const {
            return std::format("RestoreSnapshot({}…)", c.snapshot_digest.short_hex(10));
        }
        std::string operator()(const AssertStateHashCmd&) const { return "AssertStateHash"; }
    };
    return std::visit(Visitor{}, command);
}

std::string describe_response(const ResponseEnvelope& response) {
    struct Visitor {
        std::string operator()(const ControlAckPayload& p) const {
            if (p.snapshot_digest) return std::format("Snapshot {}…", p.snapshot_digest->short_hex(12));
            return std::format("Ack {}", to_string(p.acknowledged_command));
        }
        std::string operator()(const DomainAppliedPayload& p) const { return std::format("{} domain event(s)", p.events.size()); }
        std::string operator()(const DomainRejectedPayload& p) const {
            return std::format("{}: {}", p.rejection.code, p.rejection.message);
        }
        std::string operator()(const LifecycleFaultPayload& p) const {
            return std::format("{}: {}", p.failure.code, p.failure.message);
        }
        std::string operator()(const TrapFaultPayload& p) const { return std::format("Trap: {}", to_string(p.trap_code)); }
    };
    return std::visit(Visitor{}, response.payload);
}

namespace {

std::string event_message(const Event& event) {
    if (auto* e = event.as_seed_bought()) return e->message;
    if (auto* e = event.as_market_rotated()) return e->message;
    if (auto* e = event.as_crop_planted()) return e->message;
    if (auto* e = event.as_crop_harvested()) return e->message;
    if (auto* e = event.as_crop_sold()) return e->message;
    if (auto* e = event.as_plot_purchased()) return e->message;
    if (auto* e = event.as_crop_matured()) return e->message;
    return {};
}

std::vector<std::string> extract_event_messages(const ResponseEnvelope& response) {
    std::vector<std::string> out;
    for (const auto& step : response.scheduled_steps) {
        for (const auto& event : step.events) {
            std::optional<Event> decoded;
            try {
                decoded = Event::decode(event.event_kind, event.payload);
            } catch (const ModelError&) {
                continue;
            }
            std::string message = event_message(*decoded);
            if (!message.empty()) out.push_back(std::move(message));
        }
    }
    return out;
}

QueueSequencerOptions sequencer_options() { return QueueSequencerOptions{true, true}; }

QueueCommandPayload domain_command(const Command& command) {
    return DomainCmd{std::string(kActorId), std::string(command.kind()), command.payload()};
}

} // namespace

// --- SessionController ---------------------------------------------------------------------------

SessionController::SessionController(std::shared_ptr<const TermFarmCatalog> catalog,
                                     std::shared_ptr<GameComponentSandboxFactory> sandbox_factory)
    : catalog_(std::move(catalog)),
      sandbox_factory_(sandbox_factory ? std::move(sandbox_factory) : std::make_shared<WasmtimeComponentSandboxFactory>()) {
    store_ = catalog_->create_trusted_artifact_store();
    sequencer_ = make_sequencer(store_);
}

std::unique_ptr<QueueSequencer> SessionController::make_sequencer(std::shared_ptr<ContentAddressedArtifactStore> store) const {
    return std::make_unique<QueueSequencer>(std::move(store), sandbox_factory_, sequencer_options());
}

void SessionController::reset_sequencer() {
    recorded_commands_.clear();
    recorded_responses_.clear();
    activity_log_.clear();
    active_overlay_ids_.clear();
    imported_artifacts_.clear();
    current_farm = FarmView{};
    total_autonomous_event_steps = 0;
    display_tick = 0;
    last_snapshot_digest = std::nullopt;

    store_ = catalog_->create_trusted_artifact_store();
    sequencer_ = make_sequencer(store_);
}

void SessionController::start_new_session(std::uint64_t seed, const std::string& session_id) {
    reset_sequencer();

    dispatch(0, InitSessionCmd{session_id, seed, execution_profile(), StructuredValue::empty()});
    dispatch(0, LoadLogicCmd{catalog_->logic_digest()});
    for (auto& command : catalog_->inner().create_bootstrap_static_data_commands()) dispatch(0, std::move(command));
    inspect(0);
}

std::vector<std::string> SessionController::tick_real_time(std::uint64_t delta_seconds) {
    display_tick += delta_seconds;
    auto due = sequencer_->next_event_tick();
    if (due && display_tick >= *due) {
        std::uint64_t tick = display_tick;
        ResponseEnvelope advance = dispatch(tick, AdvanceClockCmd{});
        inspect(tick);
        return extract_event_messages(advance);
    }
    return {};
}

ResponseEnvelope SessionController::fast_forward(std::uint64_t delta_ticks, std::vector<std::string>* notes) {
    display_tick += delta_ticks;
    std::uint64_t tick = display_tick;
    ResponseEnvelope advance = dispatch(tick, AdvanceClockCmd{});
    inspect(tick);
    if (notes) *notes = extract_event_messages(advance);
    return advance;
}

ActionOutcome SessionController::buy_seed(const std::string& seed_id, std::uint32_t amount) {
    return domain(Command::market_buy(MarketBuy{seed_id, amount}));
}

ActionOutcome SessionController::plant_seed(const std::string& seed_id, std::optional<std::uint32_t> plot_index) {
    return domain(Command::farm_plant(FarmPlant{seed_id, plot_index}));
}

ActionOutcome SessionController::harvest(std::optional<std::uint32_t> plot_index) {
    return domain(Command::farm_harvest(FarmHarvest{plot_index}));
}

ActionOutcome SessionController::sell_crops(const std::optional<std::string>& crop_id, std::uint32_t amount) {
    InventorySell sell;
    if (crop_id) {
        sell.crop_id = crop_id;
        sell.amount = amount;
    }
    return domain(Command::inventory_sell(std::move(sell)));
}

ActionOutcome SessionController::buy_plot() { return domain(Command::farm_buy_plot()); }

ActionOutcome SessionController::rotate_market_now() { return domain(Command::market_rotate()); }

ActionOutcome SessionController::apply_live_ops_overlay(const std::string& overlay_id) {
    const CatalogStaticDataPack* overlay = catalog_->inner().find_overlay_by_id(overlay_id);
    if (!overlay) return {false, std::format("Unknown live-ops overlay '{}'.", overlay_id)};

    std::uint64_t tick = display_tick;
    ResponseEnvelope response = dispatch(tick, overlay->to_load_command());
    if (response.status != OutcomeStatus::Applied) {
        return {false, std::format("Failed to apply live-ops overlay '{}'.", overlay->metadata_or("title", overlay->id))};
    }
    active_overlay_ids_.insert(overlay->id);
    inspect(tick);
    return {true, overlay->metadata_or("appliedMessage", "Live-ops overlay applied.")};
}

Result<Sha256Digest, std::string> SessionController::create_checkpoint_snapshot() {
    ResponseEnvelope response = dispatch(display_tick, CreateSnapshotCmd{});
    if (response.status == OutcomeStatus::Applied) {
        if (auto* ack = std::get_if<ControlAckPayload>(&response.payload); ack && ack->snapshot_digest) {
            last_snapshot_digest = ack->snapshot_digest;
            return Result<Sha256Digest, std::string>::ok(*ack->snapshot_digest);
        }
    }
    return Result<Sha256Digest, std::string>::err("Failed to create snapshot.");
}

std::vector<std::uint8_t> SessionController::export_portable_replay_archive() const {
    std::map<Sha256Digest, BundledArtifact> by_digest = imported_artifacts_;
    for (auto& artifact : catalog_->inner().build_bundled_artifacts()) {
        Sha256Digest digest = artifact.digest;
        by_digest[digest] = std::move(artifact);
    }
    std::vector<BundledArtifact> artifacts;
    for (auto& [digest, artifact] : by_digest) artifacts.push_back(std::move(artifact));
    return WireCodec::encode_command_queue(recorded_commands_, artifacts);
}

std::optional<std::string> SessionController::load_portable_replay_archive(std::span<const std::uint8_t> archive_bytes) {
    DecodedCommandQueue decoded;
    try {
        decoded = WireCodec::decode_command_queue(archive_bytes, kMaxArenaNodes);
    } catch (const WireFormatError& e) {
        return std::format("Invalid replay archive: {}", e.what());
    }
    reset_sequencer();

    for (const auto& artifact : decoded.bundled_artifacts) imported_artifacts_[artifact.digest] = artifact;
    try {
        store_->import_bundled_artifacts(decoded.bundled_artifacts, true);
    } catch (const WireFormatError& e) {
        return std::format("Failed to import bundled artifacts: {}", e.what());
    }

    for (const CommandEnvelope& command : decoded.commands) {
        display_tick = command.logical_tick;
        ResponseEnvelope response = execute_and_record(command);
        if (sequencer_->state() == SequencerState::Faulted) {
            std::string detail = describe_response(response);
            reset_sequencer();
            return std::format("Failed to replay saved command #{} ({}): {}", command.sequence,
                               describe_command(command.command), detail);
        }
    }

    if (sequencer_->state() != SequencerState::Active) {
        auto state = sequencer_->state();
        reset_sequencer();
        return std::format("Replayed archive did not reach Active sequencer state (state={}).", to_string(state));
    }

    // An archive recorded with an older logic component is upgraded in-band to the current one.
    if (auto active = sequencer_->active_logic_digest(); active && *active != catalog_->logic_digest()) {
        ResponseEnvelope response =
            dispatch(display_tick, UpgradeLogicCmd{catalog_->logic_digest(), StructuredValue::empty()});
        if (response.status != OutcomeStatus::Applied) {
            std::string detail = describe_response(response);
            reset_sequencer();
            return std::format("Failed to migrate saved session to current game logic: {}", detail);
        }
    }

    inspect(display_tick);
    return std::nullopt;
}

Result<ServerValidationReport, std::string> SessionController::validate_session_on_authoritative_server() const {
    using R = Result<ServerValidationReport, std::string>;

    std::vector<std::uint8_t> upload = WireCodec::encode_command_queue(recorded_commands_);
    DecodedCommandQueue decoded;
    try {
        decoded = WireCodec::decode_command_queue(upload, kMaxArenaNodes);
    } catch (const WireFormatError& e) {
        return R::err(std::format("Server could not decode upload: {}", e.what()));
    }

    auto server_store = catalog_->create_trusted_artifact_store();
    if (!imported_artifacts_.empty()) {
        std::vector<BundledArtifact> imported;
        for (const auto& [digest, artifact] : imported_artifacts_) imported.push_back(artifact);
        try {
            server_store->import_bundled_artifacts(imported, true);
        } catch (const WireFormatError& e) {
            return R::err(std::format("Server failed to import archived artifacts: {}", e.what()));
        }
    }
    QueueSequencer server(server_store, sandbox_factory_, sequencer_options());

    auto started = std::chrono::steady_clock::now();
    std::vector<ResponseEnvelope> server_responses = server.process_queue(decoded.commands);
    auto elapsed = std::chrono::steady_clock::now() - started;

    std::size_t server_steps = 0;
    for (const auto& r : server_responses) server_steps += r.scheduled_steps.size();

    auto last_state = [](const std::vector<ResponseEnvelope>& responses) {
        for (auto it = responses.rbegin(); it != responses.rend(); ++it) {
            if (it->post_state_digest) return *it->post_state_digest;
        }
        return Sha256Digest{};
    };

    ServerValidationReport report;
    report.client_transcript_digest = rolling_transcript_digest();
    report.server_transcript_digest = server.rolling_transcript_digest();
    report.client_state_digest = last_state(recorded_responses_);
    report.server_state_digest = last_state(server_responses);
    report.is_valid = server.state() == SequencerState::Active &&
                      report.client_transcript_digest == report.server_transcript_digest &&
                      report.client_state_digest == report.server_state_digest;
    report.commands_replayed = server_responses.size();
    report.elapsed_logical_ticks = display_tick;
    report.server_event_steps = server_steps;
    report.replay_duration = std::chrono::duration_cast<std::chrono::duration<double, std::milli>>(elapsed);

    if (report.is_valid) {
        report.summary = std::format(
            "VERIFIED: {} commands across {} ticks replayed in {} event jump(s) ({:.1f} ms). State & transcript SHA-256 "
            "match bit-for-bit.",
            report.commands_replayed, display_tick, server_steps, report.replay_duration.count());
    } else {
        report.summary = std::format("DIVERGENCE DETECTED: Client ({}…) != Server ({}…).",
                                     report.client_transcript_digest.short_hex(12),
                                     report.server_transcript_digest.short_hex(12));
    }
    return R::ok(std::move(report));
}

void SessionController::refresh() { inspect(display_tick); }

void SessionController::inspect(std::uint64_t tick) {
    dispatch(tick, domain_command(Command::farm_inspect()));
}

ActionOutcome SessionController::domain(const Command& command) {
    ResponseEnvelope response = dispatch(display_tick, domain_command(command));
    return summarize_domain_outcome(response);
}

ResponseEnvelope SessionController::dispatch(std::uint64_t tick, QueueCommandPayload payload) {
    CommandEnvelope envelope{sequencer_->expected_sequence(), tick, std::move(payload)};
    return execute_and_record(std::move(envelope));
}

ResponseEnvelope SessionController::execute_and_record(CommandEnvelope envelope) {
    ResponseEnvelope response = sequencer_->process_command(envelope);
    total_autonomous_event_steps += response.scheduled_steps.size();

    if (response.status == OutcomeStatus::Applied) {
        if (auto* applied = std::get_if<DomainAppliedPayload>(&response.payload)) {
            try {
                current_farm = FarmView::decode(applied->response);
            } catch (const ModelError& e) {
                throw std::runtime_error(
                    std::string("the guest returned a farm view that does not match model/termfarm.wit: ") + e.what());
            }
        }
    }

    if (auto* load = std::get_if<LoadStaticDataCmd>(&envelope.command)) {
        if (const CatalogStaticDataPack* overlay = catalog_->inner().find_overlay_by_digest(load->content_digest)) {
            active_overlay_ids_.insert(overlay->id);
        }
    }

    activity_log_.push_back({envelope.sequence, envelope.logical_tick, describe_command(envelope.command), response.status,
                             describe_response(response), response.scheduled_steps.size(), response.next_event_tick});
    recorded_commands_.push_back(std::move(envelope));
    recorded_responses_.push_back(response);
    return response;
}

ActionOutcome SessionController::summarize_domain_outcome(const ResponseEnvelope& response) const {
    if (response.status == OutcomeStatus::Applied) {
        const std::string& message = current_farm.action_message;
        return {true, message.empty() ? "Applied." : message};
    }
    if (auto* rejected = std::get_if<DomainRejectedPayload>(&response.payload)) {
        return {false, std::format("{} ({})", rejected->rejection.message, rejected->rejection.code)};
    }
    if (auto* fault = std::get_if<LifecycleFaultPayload>(&response.payload)) {
        return {false, std::format("Lifecycle fault: {}", fault->failure.message)};
    }
    return {false, std::format("Execution fault: {}", to_string(response.status))};
}

} // namespace termfarm
