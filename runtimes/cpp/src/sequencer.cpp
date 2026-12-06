#include "wgq/sequencer.hpp"

#include <format>

#include "wgq/wire.hpp"

namespace wgq {

namespace {

template <class... Ts>
struct Overloaded : Ts... {
    using Ts::operator()...;
};
template <class... Ts>
Overloaded(Ts...) -> Overloaded<Ts...>;

// A failure while importing a snapshot into a fresh instance (traps propagate as exceptions).
struct RestoreFailure {
    LifecycleFailure failure;
};

LifecycleFailure trap_failure(const ComponentTrapError& trap) {
    return {"GuestTrapped", std::format("WASM trap ({}): {}", to_string(trap.trap_code), trap.what())};
}

ResponsePayload lifecycle_fault(LifecycleFailure failure, std::uint64_t fault_tick) {
    return LifecycleFaultPayload{std::move(failure), fault_tick};
}

} // namespace

std::string_view to_string(SequencerState state) {
    switch (state) {
    case SequencerState::Unbound: return "Unbound";
    case SequencerState::Bootstrap: return "Bootstrap";
    case SequencerState::Active: return "Active";
    case SequencerState::Faulted: return "Faulted";
    }
    return "Unknown";
}

QueueSequencer::QueueSequencer(std::shared_ptr<ArtifactStore> artifact_store,
                               std::shared_ptr<GameComponentSandboxFactory> sandbox_factory, QueueSequencerOptions options)
    : artifact_store_(std::move(artifact_store)), sandbox_factory_(std::move(sandbox_factory)), options_(options) {}

std::vector<StaticDataBindingEntry> QueueSequencer::compacted_static_data_manifest() const {
    std::vector<StaticDataBindingEntry> out;
    for (const auto& [ns, chain] : static_data_by_namespace_) out.insert(out.end(), chain.begin(), chain.end());
    return out;
}

// --- Host checkpoints --------------------------------------------------------------------------

std::optional<Sha256Digest> QueueSequencer::current_state_digest() {
    if (state_ != SequencerState::Active || !active_instance_) return std::nullopt;
    try {
        return active_instance_->compute_state_hash();
    } catch (const ComponentTrapError&) {
        state_ = SequencerState::Faulted;
        active_instance_.reset();
        return std::nullopt;
    }
}

Result<SnapshotEnvelope, LifecycleFailure> QueueSequencer::capture_snapshot() {
    using R = Result<SnapshotEnvelope, LifecycleFailure>;
    if (state_ != SequencerState::Active) {
        return R::err({"InvalidLifecycleState",
                       std::format("capture_snapshot requires Active state, found {}.", to_string(state_))});
    }
    std::uint64_t tick = current_tick_;
    GuestStateSnapshot guest_snapshot;
    try {
        auto exported = active_instance_->export_state(tick);
        if (exported.is_err()) return R::err(std::move(exported.error()));
        guest_snapshot = std::move(exported.value());
    } catch (const ComponentTrapError& trap) {
        state_ = SequencerState::Faulted;
        active_instance_.reset();
        return R::err(trap_failure(trap));
    }

    std::optional<std::uint64_t> resolved;
    if (!guest_snapshot.schedule.try_resolve_target_tick(tick, resolved) || resolved != next_event_tick_) {
        return R::err({"SnapshotScheduleMismatch", "Exported snapshot schedule did not match active NextEventTick."});
    }

    SnapshotEnvelope snapshot;
    snapshot.session_id = session_id_.value_or("");
    snapshot.sequence = expected_sequence_;
    snapshot.logical_tick = tick;
    snapshot.next_event_tick = next_event_tick_;
    snapshot.execution_profile = execution_profile_;
    snapshot.rolling_transcript_digest = rolling_transcript_digest_;
    snapshot.logic_digest = *active_logic_digest_;
    snapshot.logic_version = active_component_descriptor_->logic_version;
    snapshot.static_data_manifest = compacted_static_data_manifest();
    snapshot.guest_snapshot = std::move(guest_snapshot);
    snapshot.snapshot_digest = CanonicalHasher::compute_snapshot_digest(snapshot);
    return R::ok(std::move(snapshot));
}

Result<Sha256Digest, LifecycleFailure> QueueSequencer::resume_from_snapshot(const SnapshotEnvelope& snapshot) {
    using R = Result<Sha256Digest, LifecycleFailure>;
    if (state_ != SequencerState::Unbound) {
        return R::err({"InvalidLifecycleState",
                       std::format("resume_from_snapshot requires Unbound state, found {}.", to_string(state_))});
    }
    Sha256Digest recomputed = CanonicalHasher::compute_snapshot_digest(snapshot);
    if (recomputed != snapshot.snapshot_digest) {
        return R::err({"SnapshotDigestMismatch", std::format("Snapshot header digest {}, computed {}.",
                                                             snapshot.snapshot_digest.to_hex(), recomputed.to_hex())});
    }

    RestoredInstance restored;
    try {
        restored = instantiate_from_snapshot(snapshot);
    } catch (const RestoreFailure& f) {
        static_data_by_namespace_.clear();
        return R::err(f.failure);
    } catch (const ComponentTrapError& trap) {
        static_data_by_namespace_.clear();
        return R::err(trap_failure(trap));
    }

    active_instance_ = std::move(restored.instance);
    session_id_ = snapshot.session_id;
    execution_profile_ = snapshot.execution_profile;
    active_logic_digest_ = snapshot.logic_digest;
    active_component_descriptor_ = restored.descriptor;
    current_tick_ = snapshot.logical_tick;
    next_event_tick_ = snapshot.next_event_tick;
    rolling_transcript_digest_ = snapshot.rolling_transcript_digest;
    expected_sequence_ = snapshot.sequence;
    state_ = SequencerState::Active;
    return R::ok(restored.state_digest);
}

// --- Static data lookup API ----------------------------------------------------------------------

std::vector<std::string> QueueSequencer::active_static_data_namespaces() const {
    std::vector<std::string> out;
    for (const auto& [ns, chain] : static_data_by_namespace_) out.push_back(ns);
    return out;
}

bool QueueSequencer::has_static_data_namespace(const std::string& ns) const {
    auto it = static_data_by_namespace_.find(ns);
    return it != static_data_by_namespace_.end() && !it->second.empty();
}

std::vector<StaticDataBindingEntry> QueueSequencer::static_data_bindings(const std::string& ns) const {
    auto it = static_data_by_namespace_.find(ns);
    return it == static_data_by_namespace_.end() ? std::vector<StaticDataBindingEntry>{} : it->second;
}

std::optional<std::vector<StaticDataPack>> QueueSequencer::try_get_static_data_packs(const std::string& ns) const {
    auto it = static_data_by_namespace_.find(ns);
    if (it == static_data_by_namespace_.end() || it->second.empty()) return std::nullopt;
    std::vector<StaticDataPack> resolved;
    for (const auto& entry : it->second) {
        auto payload = artifact_store_->resolve_static_data(entry.content_digest);
        if (payload.is_err()) return std::nullopt;
        resolved.push_back({entry.ns, entry.schema_version, entry.content_digest, entry.mode, std::move(payload.value())});
    }
    return resolved;
}

std::optional<StaticDataPack> QueueSequencer::try_get_latest_static_data(const std::string& ns) const {
    auto it = static_data_by_namespace_.find(ns);
    if (it == static_data_by_namespace_.end() || it->second.empty()) return std::nullopt;
    const auto& latest = it->second.back();
    auto payload = artifact_store_->resolve_static_data(latest.content_digest);
    if (payload.is_err()) return std::nullopt;
    return StaticDataPack{latest.ns, latest.schema_version, latest.content_digest, latest.mode, std::move(payload.value())};
}

// --- Queue processing ----------------------------------------------------------------------------

std::vector<ResponseEnvelope> QueueSequencer::process_queue(std::span<const CommandEnvelope> commands) {
    std::vector<ResponseEnvelope> out;
    out.reserve(commands.size());
    for (const CommandEnvelope& cmd : commands) out.push_back(process_command(cmd));
    return out;
}

ResponseEnvelope QueueSequencer::process_command(const CommandEnvelope& envelope) {
    Steps steps;

    if (state_ == SequencerState::Faulted) {
        return emit_response(envelope, std::move(steps), OutcomeStatus::LifecycleFault,
                             lifecycle_fault({"SessionFaulted", "Queue sequencer is in the Faulted state."}, current_tick_),
                             std::nullopt);
    }

    bool is_unbound_restore =
        state_ == SequencerState::Unbound && std::holds_alternative<RestoreSnapshotCmd>(envelope.command);

    if (!is_unbound_restore && envelope.sequence != expected_sequence_) {
        state_ = SequencerState::Faulted;
        return emit_response(
            envelope, std::move(steps), OutcomeStatus::LifecycleFault,
            lifecycle_fault({"InvalidSequenceNumber",
                             std::format("Expected sequence {}, received {}.", expected_sequence_, envelope.sequence)},
                            current_tick_),
            std::nullopt);
    }

    if (state_ != SequencerState::Unbound && envelope.logical_tick < current_tick_) {
        state_ = SequencerState::Faulted;
        return emit_response(
            envelope, std::move(steps), OutcomeStatus::LifecycleFault,
            lifecycle_fault({"ClockRegression", std::format("Command tick {} regressed prior to current tick {}.",
                                                            envelope.logical_tick, current_tick_)},
                            current_tick_),
            std::nullopt);
    }

    if (auto err = validate_envelope_values(envelope)) {
        state_ = SequencerState::Faulted;
        return emit_response(envelope, std::move(steps), OutcomeStatus::LifecycleFault,
                             lifecycle_fault({"InvalidStructuredValue", *err}, current_tick_), std::nullopt);
    }

    if (state_ == SequencerState::Active) {
        if (auto fault = advance_horizon_to_tick(envelope.logical_tick, steps)) {
            state_ = SequencerState::Faulted;
            active_instance_.reset();
            return emit_response(envelope, std::move(steps), fault->status, std::move(fault->payload), std::nullopt);
        }
    }

    try {
        return std::visit(
            Overloaded{
                [&](const InitSessionCmd& c) { return handle_init_session(envelope, c, steps); },
                [&](const LoadLogicCmd& c) { return handle_load_logic(envelope, c, steps); },
                [&](const LoadStaticDataCmd& c) { return handle_load_static_data(envelope, c, steps); },
                [&](const RemoveStaticDataCmd& c) { return handle_remove_static_data(envelope, c, steps); },
                [&](const DomainCmd& c) { return handle_domain_command(envelope, c, steps); },
                [&](const AdvanceClockCmd&) { return handle_advance_clock(envelope, steps); },
                [&](const UpgradeLogicCmd& c) { return handle_upgrade_logic(envelope, c, steps); },
                [&](const CreateSnapshotCmd&) { return handle_create_snapshot(envelope, steps); },
                [&](const RestoreSnapshotCmd& c) { return handle_restore_snapshot(envelope, c, steps); },
                [&](const AssertStateHashCmd& c) { return handle_assert_state_hash(envelope, c, steps); },
            },
            envelope.command);
    } catch (const ComponentTrapError& trap) {
        state_ = SequencerState::Faulted;
        next_event_tick_ = std::nullopt;
        active_instance_.reset();
        return emit_response(envelope, std::move(steps), OutcomeStatus::TrapFault,
                             TrapFaultPayload{trap.trap_code, current_tick_}, std::nullopt);
    }
}

std::optional<QueueSequencer::HorizonFault> QueueSequencer::advance_horizon_to_tick(std::uint64_t target_tick,
                                                                                    Steps& steps) {
    std::uint32_t stepped_events = 0;
    std::uint32_t zero_tick_chain = 0;

    while (next_event_tick_ && *next_event_tick_ <= target_tick) {
        std::uint64_t ev_tick = *next_event_tick_;

        if (stepped_events >= execution_profile_.max_events_per_advance) {
            return HorizonFault{OutcomeStatus::LifecycleFault,
                                lifecycle_fault({"EventSpanLimitExceeded",
                                                 std::format("Exceeded MaxEventsPerAdvance ({}) advancing to tick {}.",
                                                             execution_profile_.max_events_per_advance, target_tick)},
                                                ev_tick)};
        }

        current_tick_ = ev_tick;
        TickOutcome outcome;
        try {
            auto result = active_instance_->step_next_event(ev_tick);
            if (result.is_err()) {
                return HorizonFault{OutcomeStatus::LifecycleFault, lifecycle_fault(std::move(result.error()), ev_tick)};
            }
            outcome = std::move(result.value());
        } catch (const ComponentTrapError& trap) {
            return HorizonFault{OutcomeStatus::TrapFault, TrapFaultPayload{trap.trap_code, ev_tick}};
        }

        steps.push_back({ev_tick, std::move(outcome.events)});
        ++stepped_events;

        if (!outcome.schedule.scheduled) {
            next_event_tick_ = std::nullopt;
            zero_tick_chain = 0;
        } else if (outcome.schedule.delta == 0) {
            ++zero_tick_chain;
            if (zero_tick_chain > execution_profile_.max_zero_tick_cascades) {
                return HorizonFault{OutcomeStatus::LifecycleFault,
                                    lifecycle_fault({"ZeroTickCascadeLimitExceeded",
                                                     std::format("Exceeded MaxZeroTickCascades ({}) at tick {}.",
                                                                 execution_profile_.max_zero_tick_cascades, ev_tick)},
                                                    ev_tick)};
            }
            next_event_tick_ = ev_tick;
        } else {
            zero_tick_chain = 0;
            if (outcome.schedule.delta > UINT64_MAX - ev_tick) {
                return HorizonFault{OutcomeStatus::LifecycleFault,
                                    lifecycle_fault({"ScheduleTickOverflow",
                                                     std::format("Tick schedule overflow at tick {}.", ev_tick)},
                                                    ev_tick)};
            }
            next_event_tick_ = ev_tick + outcome.schedule.delta;
        }
    }

    current_tick_ = target_tick;
    return std::nullopt;
}

// --- Handlers ------------------------------------------------------------------------------------

ResponseEnvelope QueueSequencer::invalid_state(const CommandEnvelope& env, Steps& steps, std::string_view command,
                                               std::string_view required) {
    return fault_lifecycle(env, steps,
                           {"InvalidLifecycleState",
                            std::format("{} requires {} state, found {}.", command, required, to_string(state_))});
}

ResponseEnvelope QueueSequencer::control_ack(const CommandEnvelope& env, Steps& steps, QueueCommandKind kind,
                                             std::optional<ComponentDescriptor> component,
                                             std::optional<Sha256Digest> snapshot,
                                             std::optional<Sha256Digest> post_state_digest) {
    return emit_response(env, std::move(steps), OutcomeStatus::Applied,
                         ControlAckPayload{kind, std::move(component), snapshot}, post_state_digest);
}

ResponseEnvelope QueueSequencer::handle_init_session(const CommandEnvelope& env, const InitSessionCmd& cmd, Steps& steps) {
    if (state_ != SequencerState::Unbound) return invalid_state(env, steps, "InitSession", "Unbound");

    session_id_ = cmd.session_id;
    initial_seed_ = cmd.initial_seed;
    execution_profile_ = cmd.profile;
    genesis_params_ = cmd.params;
    current_tick_ = env.logical_tick;
    next_event_tick_ = std::nullopt;
    state_ = SequencerState::Bootstrap;
    expected_sequence_ = env.sequence + 1;

    return control_ack(env, steps, QueueCommandKind::InitSession, std::nullopt, std::nullopt, std::nullopt);
}

ResponseEnvelope QueueSequencer::handle_load_logic(const CommandEnvelope& env, const LoadLogicCmd& cmd, Steps& steps) {
    if (state_ != SequencerState::Bootstrap) return invalid_state(env, steps, "LoadLogic", "Bootstrap");

    auto wasm = artifact_store_->resolve_logic_component(cmd.logic_digest);
    if (wasm.is_err()) return fault_lifecycle(env, steps, std::move(wasm.error()));

    auto created = sandbox_factory_->create_instance(*wasm.value(), execution_profile_);
    if (created.is_err()) return fault_lifecycle(env, steps, std::move(created.error()));
    std::unique_ptr<GameComponentInstance> instance = std::move(created.value());

    ComponentDescriptor descriptor = instance->describe();

    SessionInit cfg{session_id_.value_or(""), initial_seed_, LogicalClock{env.logical_tick, env.sequence}, genesis_params_};
    auto schedule = instance->init_session(cfg);
    if (schedule.is_err()) return fault_lifecycle(env, steps, std::move(schedule.error()));

    if (auto failure = apply_schedule(env.logical_tick, schedule.value())) {
        return fault_lifecycle(env, steps, std::move(*failure));
    }

    Sha256Digest state_digest = instance->compute_state_hash();

    active_instance_ = std::move(instance);
    active_logic_digest_ = cmd.logic_digest;
    active_component_descriptor_ = descriptor;
    current_tick_ = env.logical_tick;
    state_ = SequencerState::Active;
    expected_sequence_ = env.sequence + 1;

    return control_ack(env, steps, QueueCommandKind::LoadLogic, descriptor, std::nullopt, state_digest);
}

ResponseEnvelope QueueSequencer::handle_load_static_data(const CommandEnvelope& env, const LoadStaticDataCmd& cmd,
                                                         Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "LoadStaticData", "Active");

    auto payload = artifact_store_->resolve_static_data(cmd.content_digest);
    if (payload.is_err()) return fault_lifecycle(env, steps, std::move(payload.error()));

    if (auto err = payload.value().validate_canonical(execution_profile_.max_value_arena_nodes)) {
        return fault_lifecycle(env, steps, {"InvalidStructuredValue", *err});
    }

    StaticDataPack pack{cmd.ns, cmd.schema_version, cmd.content_digest, cmd.mode, std::move(payload.value())};
    LogicalClock clock{env.logical_tick, env.sequence};

    auto schedule = active_instance_->apply_static_data(clock, pack);
    if (schedule.is_err()) return fault_lifecycle(env, steps, std::move(schedule.error()));

    if (auto failure = apply_schedule(env.logical_tick, schedule.value())) {
        return fault_lifecycle(env, steps, std::move(*failure));
    }

    record_static_data_binding({cmd.ns, cmd.schema_version, cmd.mode, cmd.content_digest});

    expected_sequence_ = env.sequence + 1;
    auto post_digest = post_state_digest_if_enabled();
    return control_ack(env, steps, QueueCommandKind::LoadStaticData, std::nullopt, std::nullopt, post_digest);
}

ResponseEnvelope QueueSequencer::handle_remove_static_data(const CommandEnvelope& env, const RemoveStaticDataCmd& cmd,
                                                           Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "RemoveStaticData", "Active");

    LogicalClock clock{env.logical_tick, env.sequence};
    auto schedule = active_instance_->remove_static_data(clock, cmd.ns);
    if (schedule.is_err()) return fault_lifecycle(env, steps, std::move(schedule.error()));

    if (auto failure = apply_schedule(env.logical_tick, schedule.value())) {
        return fault_lifecycle(env, steps, std::move(*failure));
    }

    static_data_by_namespace_.erase(cmd.ns);
    expected_sequence_ = env.sequence + 1;
    auto post_digest = post_state_digest_if_enabled();
    return control_ack(env, steps, QueueCommandKind::RemoveStaticData, std::nullopt, std::nullopt, post_digest);
}

ResponseEnvelope QueueSequencer::handle_domain_command(const CommandEnvelope& env, const DomainCmd& cmd, Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "DomainCommand", "Active");

    DomainCommand guest_cmd{LogicalClock{env.logical_tick, env.sequence}, cmd.actor_id, cmd.command_kind, cmd.payload};
    auto result = active_instance_->apply_command(guest_cmd);

    expected_sequence_ = env.sequence + 1;

    if (result.is_err()) {
        auto digest = post_state_digest_if_enabled();
        return emit_response(env, std::move(steps), OutcomeStatus::DomainRejected,
                             DomainRejectedPayload{std::move(result.error())}, digest);
    }

    CommandOutcome& outcome = result.value();
    if (auto failure = apply_schedule(env.logical_tick, outcome.schedule)) {
        return fault_lifecycle(env, steps, std::move(*failure));
    }
    auto digest = post_state_digest_if_enabled();
    return emit_response(env, std::move(steps), OutcomeStatus::Applied,
                         DomainAppliedPayload{std::move(outcome.response), std::move(outcome.events)}, digest);
}

ResponseEnvelope QueueSequencer::handle_advance_clock(const CommandEnvelope& env, Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "AdvanceClock", "Active");
    expected_sequence_ = env.sequence + 1;
    auto digest = post_state_digest_if_enabled();
    return control_ack(env, steps, QueueCommandKind::AdvanceClock, std::nullopt, std::nullopt, digest);
}

ResponseEnvelope QueueSequencer::handle_upgrade_logic(const CommandEnvelope& env, const UpgradeLogicCmd& cmd, Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "UpgradeLogic", "Active");

    auto target = artifact_store_->resolve_logic_component(cmd.target_logic_digest);
    if (target.is_err()) return handle_upgrade_failure(env, steps, std::move(target.error()));

    auto exported = active_instance_->export_state(env.logical_tick);
    if (exported.is_err()) return fault_lifecycle(env, steps, std::move(exported.error()));

    auto created = sandbox_factory_->create_instance(*target.value(), execution_profile_);
    if (created.is_err()) return handle_upgrade_failure(env, steps, std::move(created.error()));
    std::unique_ptr<GameComponentInstance> candidate = std::move(created.value());

    LogicalClock clock{env.logical_tick, env.sequence};
    SemVer from_version = active_component_descriptor_->logic_version;
    std::vector<StaticDataBindingEntry> manifest = compacted_static_data_manifest();

    struct Migrated {
        ComponentDescriptor descriptor;
        std::optional<std::uint64_t> next_tick;
        Sha256Digest hash;
    };
    using StepResult = Result<Migrated, LifecycleFailure>;

    auto migrate = [&]() -> StepResult {
        ComponentDescriptor new_desc = candidate->describe();
        for (const auto& binding : manifest) {
            auto data = artifact_store_->resolve_static_data(binding.content_digest);
            if (data.is_err()) return StepResult::err(std::move(data.error()));
            StaticDataPack pack{binding.ns, binding.schema_version, binding.content_digest, binding.mode,
                                std::move(data.value())};
            auto applied = candidate->apply_static_data(clock, pack);
            if (applied.is_err()) return StepResult::err(std::move(applied.error()));
        }

        auto schedule = candidate->migrate_state(clock, from_version, exported.value(), cmd.migration_params);
        if (schedule.is_err()) return StepResult::err(std::move(schedule.error()));
        std::optional<std::uint64_t> next_tick;
        if (!schedule.value().try_resolve_target_tick(env.logical_tick, next_tick)) {
            return StepResult::err({"ScheduleTickOverflow", "Migrated schedule overflowed u64 tick range."});
        }
        Sha256Digest hash = candidate->compute_state_hash();
        return StepResult::ok({std::move(new_desc), next_tick, hash});
    };

    std::optional<StepResult> result;
    std::optional<ComponentTrapError> trap;
    try {
        result.emplace(migrate());
    } catch (const ComponentTrapError& t) {
        trap.emplace(t);
    }

    if (trap) {
        if (!options_.atomic_upgrade_rollback) throw *trap;
        expected_sequence_ = env.sequence + 1;
        auto old_hash = try_state_hash();
        return emit_response(env, std::move(steps), OutcomeStatus::TrapFault,
                             TrapFaultPayload{trap->trap_code, env.logical_tick}, old_hash);
    }

    if (result->is_err()) return handle_upgrade_failure(env, steps, std::move(result->error()));

    Migrated& migrated = result->value();
    active_instance_ = std::move(candidate);
    active_logic_digest_ = cmd.target_logic_digest;
    active_component_descriptor_ = migrated.descriptor;
    next_event_tick_ = migrated.next_tick;
    expected_sequence_ = env.sequence + 1;
    return control_ack(env, steps, QueueCommandKind::UpgradeLogic, migrated.descriptor, std::nullopt, migrated.hash);
}

ResponseEnvelope QueueSequencer::handle_upgrade_failure(const CommandEnvelope& env, Steps& steps, LifecycleFailure failure) {
    if (options_.atomic_upgrade_rollback && active_instance_) {
        expected_sequence_ = env.sequence + 1;
        auto old_hash = try_state_hash();
        return emit_response(env, std::move(steps), OutcomeStatus::LifecycleFault,
                             lifecycle_fault(std::move(failure), env.logical_tick), old_hash);
    }
    return fault_lifecycle(env, steps, std::move(failure));
}

ResponseEnvelope QueueSequencer::handle_create_snapshot(const CommandEnvelope& env, Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "CreateSnapshot", "Active");

    auto exported = active_instance_->export_state(env.logical_tick);
    if (exported.is_err()) return fault_lifecycle(env, steps, std::move(exported.error()));
    GuestStateSnapshot guest_snapshot = std::move(exported.value());

    std::optional<std::uint64_t> resolved;
    if (!guest_snapshot.schedule.try_resolve_target_tick(env.logical_tick, resolved) || resolved != next_event_tick_) {
        return fault_lifecycle(env, steps,
                               {"SnapshotScheduleMismatch", "Exported snapshot schedule did not match active NextEventTick."});
    }

    SnapshotEnvelope snapshot;
    snapshot.session_id = session_id_.value_or("");
    snapshot.sequence = env.sequence;
    snapshot.logical_tick = env.logical_tick;
    snapshot.next_event_tick = next_event_tick_;
    snapshot.execution_profile = execution_profile_;
    snapshot.rolling_transcript_digest = rolling_transcript_digest_;
    snapshot.logic_digest = *active_logic_digest_;
    snapshot.logic_version = active_component_descriptor_->logic_version;
    snapshot.static_data_manifest = compacted_static_data_manifest();
    Sha256Digest state_digest = guest_snapshot.state_digest;
    snapshot.guest_snapshot = std::move(guest_snapshot);
    snapshot.snapshot_digest = CanonicalHasher::compute_snapshot_digest(snapshot);
    Sha256Digest snapshot_digest = snapshot.snapshot_digest;

    if (auto err = artifact_store_->store_snapshot(std::move(snapshot))) {
        return fault_lifecycle(env, steps, {"SnapshotStoreFailed", *err});
    }

    expected_sequence_ = env.sequence + 1;
    return control_ack(env, steps, QueueCommandKind::CreateSnapshot, std::nullopt, snapshot_digest, state_digest);
}

ResponseEnvelope QueueSequencer::handle_restore_snapshot(const CommandEnvelope& env, const RestoreSnapshotCmd& cmd,
                                                         Steps& steps) {
    if (state_ != SequencerState::Unbound) return invalid_state(env, steps, "RestoreSnapshot", "Unbound");

    auto resolved = artifact_store_->resolve_snapshot(cmd.snapshot_digest);
    if (resolved.is_err()) return fault_lifecycle(env, steps, std::move(resolved.error()));
    SnapshotEnvelope snap = std::move(resolved.value());

    if (env.logical_tick < snap.logical_tick) {
        return fault_lifecycle(env, steps,
                               {"ClockRegression", std::format("RestoreSnapshot tick {} precedes snapshot tick {}.",
                                                               env.logical_tick, snap.logical_tick)});
    }

    RestoredInstance restored;
    try {
        restored = instantiate_from_snapshot(snap);
    } catch (const RestoreFailure& f) {
        return fault_lifecycle(env, steps, LifecycleFailure(f.failure));
    }

    Sha256Digest restored_hash = restored.state_digest;
    active_instance_ = std::move(restored.instance);
    session_id_ = snap.session_id;
    execution_profile_ = snap.execution_profile;
    active_logic_digest_ = snap.logic_digest;
    active_component_descriptor_ = restored.descriptor;
    current_tick_ = snap.logical_tick;
    next_event_tick_ = snap.next_event_tick;
    rolling_transcript_digest_ = snap.rolling_transcript_digest;
    state_ = SequencerState::Active;
    expected_sequence_ = env.sequence + 1;

    if (env.logical_tick > snap.logical_tick) {
        if (auto fault = advance_horizon_to_tick(env.logical_tick, steps)) {
            state_ = SequencerState::Faulted;
            active_instance_.reset();
            return emit_response(env, std::move(steps), fault->status, std::move(fault->payload), std::nullopt);
        }
        restored_hash = active_instance_->compute_state_hash();
    }

    return control_ack(env, steps, QueueCommandKind::RestoreSnapshot, restored.descriptor, cmd.snapshot_digest, restored_hash);
}

QueueSequencer::RestoredInstance QueueSequencer::instantiate_from_snapshot(const SnapshotEnvelope& snap) {
    auto wasm = artifact_store_->resolve_logic_component(snap.logic_digest);
    if (wasm.is_err()) throw RestoreFailure{std::move(wasm.error())};

    auto created = sandbox_factory_->create_instance(*wasm.value(), snap.execution_profile);
    if (created.is_err()) throw RestoreFailure{std::move(created.error())};
    std::unique_ptr<GameComponentInstance> instance = std::move(created.value());

    ComponentDescriptor descriptor = instance->describe();
    LogicalClock restore_clock{snap.logical_tick, snap.sequence};

    static_data_by_namespace_.clear();
    for (const auto& entry : snap.static_data_manifest) {
        auto payload = artifact_store_->resolve_static_data(entry.content_digest);
        if (payload.is_err()) throw RestoreFailure{std::move(payload.error())};
        StaticDataPack pack{entry.ns, entry.schema_version, entry.content_digest, entry.mode, std::move(payload.value())};
        auto applied = instance->apply_static_data(restore_clock, pack);
        if (applied.is_err()) throw RestoreFailure{std::move(applied.error())};
        record_static_data_binding(entry);
    }

    auto imported = instance->import_state(snap.guest_snapshot);
    if (imported.is_err()) throw RestoreFailure{std::move(imported.error())};
    std::optional<std::uint64_t> resolved;
    if (!imported.value().try_resolve_target_tick(snap.logical_tick, resolved) || resolved != snap.next_event_tick) {
        throw RestoreFailure{{"SnapshotScheduleMismatch", "Imported guest schedule did not match snapshot header NextEventTick."}};
    }

    Sha256Digest restored_hash = instance->compute_state_hash();
    if (restored_hash != snap.guest_snapshot.state_digest) {
        throw RestoreFailure{{"RestoredStateHashMismatch",
                              std::format("Expected state digest {}, computed {}.", snap.guest_snapshot.state_digest.to_hex(),
                                          restored_hash.to_hex())}};
    }
    return {std::move(instance), std::move(descriptor), restored_hash};
}

ResponseEnvelope QueueSequencer::handle_assert_state_hash(const CommandEnvelope& env, const AssertStateHashCmd& cmd,
                                                          Steps& steps) {
    if (state_ != SequencerState::Active) return invalid_state(env, steps, "AssertStateHash", "Active");

    Sha256Digest actual = active_instance_->compute_state_hash();
    if (actual != cmd.expected_state_digest) {
        return fault_lifecycle(env, steps,
                               {"StateHashAssertionFailed", std::format("Expected state hash {}, actual {}.",
                                                                        cmd.expected_state_digest.to_hex(), actual.to_hex())});
    }

    expected_sequence_ = env.sequence + 1;
    return control_ack(env, steps, QueueCommandKind::AssertStateHash, std::nullopt, std::nullopt, actual);
}

// --- Helpers -------------------------------------------------------------------------------------

std::optional<LifecycleFailure> QueueSequencer::apply_schedule(std::uint64_t anchor_tick, const EventSchedule& schedule) {
    std::optional<std::uint64_t> next;
    if (!schedule.try_resolve_target_tick(anchor_tick, next)) {
        return LifecycleFailure{"ScheduleTickOverflow", std::format("Event schedule overflowed u64 at tick {}.", anchor_tick)};
    }
    next_event_tick_ = next;
    return std::nullopt;
}

void QueueSequencer::record_static_data_binding(StaticDataBindingEntry entry) {
    if (entry.mode == DataLoadMode::ReplaceAll) {
        static_data_by_namespace_[entry.ns] = {entry};
    } else {
        static_data_by_namespace_[entry.ns].push_back(std::move(entry));
    }
}

std::optional<std::string> QueueSequencer::validate_envelope_values(const CommandEnvelope& envelope) const {
    return std::visit(
        Overloaded{
            [](const InitSessionCmd& c) { return c.params.validate_canonical(c.profile.max_value_arena_nodes); },
            [&](const DomainCmd& c) { return c.payload.validate_canonical(execution_profile_.max_value_arena_nodes); },
            [&](const UpgradeLogicCmd& c) {
                return c.migration_params.validate_canonical(execution_profile_.max_value_arena_nodes);
            },
            [](const auto&) -> std::optional<std::string> { return std::nullopt; },
        },
        envelope.command);
}

std::optional<Sha256Digest> QueueSequencer::post_state_digest_if_enabled() {
    if (!options_.emit_state_hash_every_command) return std::nullopt;
    return active_instance_->compute_state_hash();
}

std::optional<Sha256Digest> QueueSequencer::try_state_hash() {
    try {
        return active_instance_->compute_state_hash();
    } catch (const ComponentTrapError&) {
        return std::nullopt;
    }
}

ResponseEnvelope QueueSequencer::fault_lifecycle(const CommandEnvelope& env, Steps& steps, LifecycleFailure failure) {
    state_ = SequencerState::Faulted;
    next_event_tick_ = std::nullopt;
    active_instance_.reset();
    return emit_response(env, std::move(steps), OutcomeStatus::LifecycleFault,
                         lifecycle_fault(std::move(failure), current_tick_), std::nullopt);
}

ResponseEnvelope QueueSequencer::emit_response(const CommandEnvelope& env, Steps&& steps, OutcomeStatus status,
                                               ResponsePayload payload, std::optional<Sha256Digest> post_state_digest) {
    ResponseEnvelope response;
    response.sequence = env.sequence;
    response.logical_tick = env.logical_tick;
    response.scheduled_steps = std::move(steps);
    response.status = status;
    response.payload = std::move(payload);
    response.next_event_tick = next_event_tick_;
    response.post_state_digest = post_state_digest;

    Sha256Digest command_hash = CanonicalHasher::hash_command(env);
    Sha256Digest body_hash = CanonicalHasher::hash_response_body(response);
    rolling_transcript_digest_ = CanonicalHasher::advance_transcript_digest(rolling_transcript_digest_, command_hash, body_hash);
    response.rolling_transcript_digest = rolling_transcript_digest_;
    return response;
}

} // namespace wgq
