#pragma once

#include <chrono>
#include <filesystem>
#include <map>
#include <memory>
#include <set>
#include <string>
#include <vector>

#include "model.hpp"
#include "wgq/artifacts.hpp"
#include "wgq/result.hpp"
#include "wgq/sequencer.hpp"
#include "wgq/wasmtime_sandbox.hpp"

namespace termfarm {

inline constexpr const char* kActorId = "farmer";
inline constexpr std::uint32_t kMaxArenaNodes = 65'536;

// Presentation view over a catalog static data pack carrying optional host UI metadata (title, icon, appliedMessage).
struct StaticDataPackArtifact {
    std::string id;
    std::string title;
    std::string icon;
    std::string applied_message;
    wgq::Sha256Digest digest;
};

// Thin wrapper over the game-agnostic ArtifactCatalog loader.
class TermFarmCatalog {
public:
    static constexpr const char* kArtifactsEnv = "TERMFARM_ARTIFACTS";

    // Loads <artifacts_dir>/catalog.json. Throws wgq::CatalogError.
    static TermFarmCatalog load(const std::filesystem::path& artifacts_dir);

    // $TERMFARM_ARTIFACTS, else the nearest `artifacts` or `examples/termfarm/artifacts` directory above
    // the executable or the working directory, else the directory this source tree was built from.
    static std::filesystem::path default_artifacts_dir(const std::filesystem::path& executable = {});

    const wgq::ArtifactCatalog& inner() const { return inner_; }
    const std::filesystem::path& artifacts_dir() const { return artifacts_dir_; }
    const wgq::Sha256Digest& logic_digest() const { return inner_.logic.digest; }

    std::vector<StaticDataPackArtifact> live_ops_overlays() const;
    std::shared_ptr<wgq::ContentAddressedArtifactStore> create_trusted_artifact_store() const {
        return inner_.create_artifact_store(true, true);
    }

private:
    static StaticDataPackArtifact describe(const wgq::CatalogStaticDataPack& pack);

    wgq::ArtifactCatalog inner_;
    std::filesystem::path artifacts_dir_;
};

struct QueueActivityEntry {
    std::uint64_t sequence = 0;
    std::uint64_t tick = 0;
    std::string command_summary;
    wgq::OutcomeStatus status = wgq::OutcomeStatus::Applied;
    std::string detail;
    std::size_t stepped_events = 0;
    std::optional<std::uint64_t> next_event_tick;
};

struct ServerValidationReport {
    bool is_valid = false;
    std::size_t commands_replayed = 0;
    std::uint64_t elapsed_logical_ticks = 0;
    std::size_t server_event_steps = 0;
    wgq::Sha256Digest client_state_digest;
    wgq::Sha256Digest server_state_digest;
    wgq::Sha256Digest client_transcript_digest;
    wgq::Sha256Digest server_transcript_digest;
    std::chrono::duration<double, std::milli> replay_duration{};
    std::string summary;
};

// The result of a player action: whether it was applied and a message to show.
struct ActionOutcome {
    bool success = false;
    std::string message;
};

// The default execution profile, shared with the Rust and .NET clients so `.wgqi` archives replay identically.
wgq::ExecutionProfile execution_profile();

// Thin, game-data-free session controller connecting a front-end to the QueueSequencer and the
// TermFarm catalog. It contains no game balance data or rules.
class SessionController {
public:
    // Runs the game logic in the native Wasmtime sandbox unless another factory is given.
    explicit SessionController(std::shared_ptr<const TermFarmCatalog> catalog,
                               std::shared_ptr<wgq::GameComponentSandboxFactory> sandbox_factory = nullptr);

    const TermFarmCatalog& catalog() const { return *catalog_; }
    const std::vector<wgq::CommandEnvelope>& recorded_commands() const { return recorded_commands_; }
    const std::vector<wgq::ResponseEnvelope>& recorded_responses() const { return recorded_responses_; }
    const std::vector<QueueActivityEntry>& activity_log() const { return activity_log_; }
    bool is_overlay_active(const std::string& overlay_id) const { return active_overlay_ids_.contains(overlay_id); }
    const wgq::Sha256Digest& logic_digest() const { return catalog_->logic_digest(); }
    std::optional<std::uint64_t> next_event_tick() const { return sequencer_->next_event_tick(); }
    wgq::Sha256Digest rolling_transcript_digest() const { return sequencer_->rolling_transcript_digest(); }
    const std::optional<wgq::ComponentDescriptor>& component_info() const { return sequencer_->active_component_descriptor(); }
    wgq::SequencerState sequencer_state() const { return sequencer_->state(); }
    std::vector<std::string> active_static_data_namespaces() const { return sequencer_->active_static_data_namespaces(); }

    // Starts a fresh session: InitSession, LoadLogic and the catalog's bootstrap static data packs.
    void start_new_session(std::uint64_t seed, const std::string& session_id);

    // Advances the display tick in real time. Calls into the guest (AdvanceClock) ONLY when the display
    // tick reaches the next scheduled event, so idle seconds make zero WASM calls. Returns event messages.
    std::vector<std::string> tick_real_time(std::uint64_t delta_seconds);

    // Fast-forwards logical time by `delta_ticks` in O(events) WASM calls.
    wgq::ResponseEnvelope fast_forward(std::uint64_t delta_ticks, std::vector<std::string>* notes = nullptr);

    ActionOutcome buy_seed(const std::string& seed_id, std::uint32_t amount);
    ActionOutcome plant_seed(const std::string& seed_id, std::optional<std::uint32_t> plot_index = std::nullopt);
    ActionOutcome harvest(std::optional<std::uint32_t> plot_index = std::nullopt);
    ActionOutcome sell_crops(const std::optional<std::string>& crop_id = std::nullopt, std::uint32_t amount = 0);
    ActionOutcome buy_plot();
    ActionOutcome rotate_market_now();

    // Applies a catalog-published live-ops LoadStaticData overlay pack in-band.
    ActionOutcome apply_live_ops_overlay(const std::string& overlay_id);

    wgq::Result<wgq::Sha256Digest, std::string> create_checkpoint_snapshot();

    // Encodes the command stream plus all required artifacts into a portable WGQI archive.
    std::vector<std::uint8_t> export_portable_replay_archive() const;
    // Replays an archive. Returns an error message on failure (the session is reset).
    std::optional<std::string> load_portable_replay_archive(std::span<const std::uint8_t> archive_bytes);

    // Simulates uploading only the compact command envelopes (referencing 32-byte digests) to an
    // authoritative server enforcing a strict trusted artifact catalog.
    wgq::Result<ServerValidationReport, std::string> validate_session_on_authoritative_server() const;

    // Re-reads the current farm view from the guest at the current display tick.
    void refresh();

    FarmView current_farm;
    std::uint64_t display_tick = 0;
    std::size_t total_autonomous_event_steps = 0;
    std::optional<wgq::Sha256Digest> last_snapshot_digest;

private:
    std::unique_ptr<wgq::QueueSequencer> make_sequencer(std::shared_ptr<wgq::ContentAddressedArtifactStore> store) const;
    void reset_sequencer();
    void inspect(std::uint64_t tick);
    ActionOutcome domain(const Command& command);
    wgq::ResponseEnvelope dispatch(std::uint64_t tick, wgq::QueueCommandPayload payload);
    wgq::ResponseEnvelope execute_and_record(wgq::CommandEnvelope envelope);
    ActionOutcome summarize_domain_outcome(const wgq::ResponseEnvelope& response) const;

    std::shared_ptr<const TermFarmCatalog> catalog_;
    std::shared_ptr<wgq::GameComponentSandboxFactory> sandbox_factory_;
    std::vector<wgq::CommandEnvelope> recorded_commands_;
    std::vector<wgq::ResponseEnvelope> recorded_responses_;
    std::vector<QueueActivityEntry> activity_log_;
    std::set<std::string> active_overlay_ids_;
    std::map<wgq::Sha256Digest, wgq::BundledArtifact> imported_artifacts_;
    std::shared_ptr<wgq::ContentAddressedArtifactStore> store_;
    std::unique_ptr<wgq::QueueSequencer> sequencer_;
};

std::string describe_command(const wgq::QueueCommandPayload& command);
std::string describe_response(const wgq::ResponseEnvelope& response);

} // namespace termfarm
