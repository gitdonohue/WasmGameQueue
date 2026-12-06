#pragma once

// Canonical ABI types of wit/game-queue.wit and conversions to and from the protocol types.
// Lifting throws ComponentTrapError(ComponentAbiViolation) when a value is malformed.

#include "canonical_abi.hpp"
#include "wgq/protocol.hpp"

namespace wgq::wit {

abi::Ty digest();
abi::Ty semver();
abi::Ty structured_value();
abi::Ty logical_clock();
abi::Ty event_schedule();
abi::Ty session_init();
abi::Ty static_data_pack();
abi::Ty domain_command();
abi::Ty command_outcome();
abi::Ty tick_outcome();
abi::Ty domain_rejection();
abi::Ty lifecycle_failure();
abi::Ty state_snapshot();
abi::Ty component_descriptor();

abi::Val to_semver(const SemVer& v);
abi::Val to_clock(const LogicalClock& c);
abi::Val to_structured_value(const StructuredValue& v);
abi::Val to_session_init(const SessionInit& init);
abi::Val to_static_data_pack(const StaticDataPack& pack);
abi::Val to_domain_command(const DomainCommand& cmd);
abi::Val to_snapshot(const GuestStateSnapshot& snapshot);

Sha256Digest from_digest(const abi::Val& v);
EventSchedule from_schedule(const abi::Val& v);
LifecycleFailure from_failure(const abi::Val& v);
ComponentDescriptor from_descriptor(const abi::Val& v);
CommandOutcome from_command_outcome(const abi::Val& v, std::uint32_t max_arena_nodes);
TickOutcome from_tick_outcome(const abi::Val& v, std::uint32_t max_arena_nodes);
DomainRejection from_rejection(const abi::Val& v, std::uint32_t max_arena_nodes);
GuestStateSnapshot from_snapshot(const abi::Val& v, std::uint32_t max_arena_nodes);

// Splits a lifted result<T, E>: returns true for ok, and the payload through `payload`.
bool split_result(const abi::Val& v, const abi::Val*& payload);

} // namespace wgq::wit
