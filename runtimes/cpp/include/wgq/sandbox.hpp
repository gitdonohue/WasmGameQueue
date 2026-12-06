#pragma once

#include <memory>
#include <span>

#include "wgq/protocol.hpp"
#include "wgq/result.hpp"

namespace wgq {

// An instantiated guest game logic component matching wit/game-queue.wit. Every method throws
// ComponentTrapError when the guest traps; guest-level failures are returned in the Result.
class GameComponentInstance {
public:
    virtual ~GameComponentInstance() = default;

    virtual ComponentDescriptor describe() = 0;
    virtual Result<EventSchedule, LifecycleFailure> init_session(const SessionInit& config) = 0;
    virtual Result<EventSchedule, LifecycleFailure> apply_static_data(LogicalClock clock,
                                                                      const StaticDataPack& pack) = 0;
    virtual Result<EventSchedule, LifecycleFailure> remove_static_data(LogicalClock clock,
                                                                       const std::string& ns) = 0;
    virtual Result<TickOutcome, LifecycleFailure> step_next_event(std::uint64_t tick) = 0;
    virtual Result<CommandOutcome, DomainRejection> apply_command(const DomainCommand& cmd) = 0;
    virtual Sha256Digest compute_state_hash() = 0;
    virtual Result<GuestStateSnapshot, LifecycleFailure> export_state(std::uint64_t tick) = 0;
    virtual Result<EventSchedule, LifecycleFailure> import_state(const GuestStateSnapshot& snapshot) = 0;
    virtual Result<EventSchedule, LifecycleFailure> migrate_state(LogicalClock clock, SemVer from_logic_version,
                                                                  const GuestStateSnapshot& prior_state,
                                                                  const StructuredValue& migration_params) = 0;
};

// Validates and instantiates guest components under an ExecutionProfile.
class GameComponentSandboxFactory {
public:
    virtual ~GameComponentSandboxFactory() = default;

    virtual Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>
    create_instance(std::span<const std::uint8_t> component_bytes, const ExecutionProfile& profile) = 0;
};

// Pre-instantiation inspector enforcing the deterministic WebAssembly subset: zero ambient/WASI
// host imports, no shared memories and no memory64.
struct WasmDeterministicValidator {
    // Returns the failure, or nullopt when the binary is acceptable.
    static std::optional<LifecycleFailure> validate(std::span<const std::uint8_t> wasm_bytes);
};

// Returns the top-level core modules of a component binary.
Result<std::vector<std::span<const std::uint8_t>>, LifecycleFailure>
extract_core_modules(std::span<const std::uint8_t> component);

} // namespace wgq
