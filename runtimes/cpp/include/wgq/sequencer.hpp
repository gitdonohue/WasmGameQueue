#pragma once

#include <map>
#include <memory>
#include <string>
#include <vector>

#include "wgq/artifacts.hpp"
#include "wgq/sandbox.hpp"

namespace wgq {

// Lifecycle states of a QueueSequencer (docs/architecture.md 5.1).
enum class SequencerState : std::uint8_t { Unbound = 0, Bootstrap = 1, Active = 2, Faulted = 3 };

std::string_view to_string(SequencerState state);

struct QueueSequencerOptions {
    bool emit_state_hash_every_command = false;
    bool atomic_upgrade_rollback = true;
};

// The deterministic command queue runner and Next-Event Horizon Scheduler (docs/architecture.md
// 3.1 and 5). It also offers a read-only lookup API over the active static data namespaces.
class QueueSequencer {
public:
    QueueSequencer(std::shared_ptr<ArtifactStore> artifact_store, std::shared_ptr<GameComponentSandboxFactory> sandbox_factory,
                   QueueSequencerOptions options = {});

    QueueSequencer(const QueueSequencer&) = delete;
    QueueSequencer& operator=(const QueueSequencer&) = delete;
    QueueSequencer(QueueSequencer&&) = default;
    QueueSequencer& operator=(QueueSequencer&&) = default;

    ArtifactStore& artifact_store() { return *artifact_store_; }
    const ArtifactStore& artifact_store() const { return *artifact_store_; }

    SequencerState state() const { return state_; }
    const std::optional<std::string>& session_id() const { return session_id_; }
    std::uint64_t expected_sequence() const { return expected_sequence_; }
    std::uint64_t current_tick() const { return current_tick_; }
    std::optional<std::uint64_t> next_event_tick() const { return next_event_tick_; }
    const Sha256Digest& rolling_transcript_digest() const { return rolling_transcript_digest_; }
    const std::optional<Sha256Digest>& active_logic_digest() const { return active_logic_digest_; }
    const std::optional<ComponentDescriptor>& active_component_descriptor() const { return active_component_descriptor_; }

    std::vector<StaticDataBindingEntry> compacted_static_data_manifest() const;

    // Host checkpoints (outside the command stream).
    std::optional<Sha256Digest> current_state_digest();
    Result<SnapshotEnvelope, LifecycleFailure> capture_snapshot();
    Result<Sha256Digest, LifecycleFailure> resume_from_snapshot(const SnapshotEnvelope& snapshot);

    // Read-only static data lookups (zero WASM calls).
    std::vector<std::string> active_static_data_namespaces() const;
    bool has_static_data_namespace(const std::string& ns) const;
    std::vector<StaticDataBindingEntry> static_data_bindings(const std::string& ns) const;
    std::optional<std::vector<StaticDataPack>> try_get_static_data_packs(const std::string& ns) const;
    std::optional<StaticDataPack> try_get_latest_static_data(const std::string& ns) const;

    std::vector<ResponseEnvelope> process_queue(std::span<const CommandEnvelope> commands);
    ResponseEnvelope process_command(const CommandEnvelope& envelope);

private:
    using Steps = std::vector<ScheduledEventStep>;
    struct HorizonFault {
        OutcomeStatus status;
        ResponsePayload payload;
    };
    struct RestoredInstance {
        std::unique_ptr<GameComponentInstance> instance;
        ComponentDescriptor descriptor;
        Sha256Digest state_digest;
    };

    std::optional<HorizonFault> advance_horizon_to_tick(std::uint64_t target_tick, Steps& steps);

    ResponseEnvelope handle_init_session(const CommandEnvelope& env, const InitSessionCmd& cmd, Steps& steps);
    ResponseEnvelope handle_load_logic(const CommandEnvelope& env, const LoadLogicCmd& cmd, Steps& steps);
    ResponseEnvelope handle_load_static_data(const CommandEnvelope& env, const LoadStaticDataCmd& cmd, Steps& steps);
    ResponseEnvelope handle_remove_static_data(const CommandEnvelope& env, const RemoveStaticDataCmd& cmd, Steps& steps);
    ResponseEnvelope handle_domain_command(const CommandEnvelope& env, const DomainCmd& cmd, Steps& steps);
    ResponseEnvelope handle_advance_clock(const CommandEnvelope& env, Steps& steps);
    ResponseEnvelope handle_upgrade_logic(const CommandEnvelope& env, const UpgradeLogicCmd& cmd, Steps& steps);
    ResponseEnvelope handle_upgrade_failure(const CommandEnvelope& env, Steps& steps, LifecycleFailure failure);
    ResponseEnvelope handle_create_snapshot(const CommandEnvelope& env, Steps& steps);
    ResponseEnvelope handle_restore_snapshot(const CommandEnvelope& env, const RestoreSnapshotCmd& cmd, Steps& steps);
    ResponseEnvelope handle_assert_state_hash(const CommandEnvelope& env, const AssertStateHashCmd& cmd, Steps& steps);

    RestoredInstance instantiate_from_snapshot(const SnapshotEnvelope& snapshot);
    std::optional<LifecycleFailure> apply_schedule(std::uint64_t anchor_tick, const EventSchedule& schedule);
    void record_static_data_binding(StaticDataBindingEntry entry);
    std::optional<std::string> validate_envelope_values(const CommandEnvelope& envelope) const;
    std::optional<Sha256Digest> post_state_digest_if_enabled();
    std::optional<Sha256Digest> try_state_hash();

    ResponseEnvelope invalid_state(const CommandEnvelope& env, Steps& steps, std::string_view command,
                                   std::string_view required);
    ResponseEnvelope fault_lifecycle(const CommandEnvelope& env, Steps& steps, LifecycleFailure failure);
    ResponseEnvelope emit_response(const CommandEnvelope& env, Steps&& steps, OutcomeStatus status, ResponsePayload payload,
                                   std::optional<Sha256Digest> post_state_digest);
    ResponseEnvelope control_ack(const CommandEnvelope& env, Steps& steps, QueueCommandKind kind,
                                 std::optional<ComponentDescriptor> component, std::optional<Sha256Digest> snapshot,
                                 std::optional<Sha256Digest> post_state_digest);

    std::shared_ptr<ArtifactStore> artifact_store_;
    std::shared_ptr<GameComponentSandboxFactory> sandbox_factory_;
    QueueSequencerOptions options_;
    std::map<std::string, std::vector<StaticDataBindingEntry>> static_data_by_namespace_;
    std::unique_ptr<GameComponentInstance> active_instance_;

    SequencerState state_ = SequencerState::Unbound;
    std::optional<std::string> session_id_;
    std::uint64_t initial_seed_ = 0;
    StructuredValue genesis_params_;
    ExecutionProfile execution_profile_;
    std::uint64_t expected_sequence_ = 0;
    std::uint64_t current_tick_ = 0;
    std::optional<std::uint64_t> next_event_tick_;
    Sha256Digest rolling_transcript_digest_;
    std::optional<Sha256Digest> active_logic_digest_;
    std::optional<ComponentDescriptor> active_component_descriptor_;
};

} // namespace wgq
