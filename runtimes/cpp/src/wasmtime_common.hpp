#pragma once

// Helpers shared by the Wasmtime sandboxes (core module + host Canonical ABI, and native components).

#include <memory>
#include <string>
#include <tuple>

#include <wasm.h>
#include <wasmtime.h>

#include "wgq/protocol.hpp"

namespace wgq::wtime {

LifecycleFailure instantiation_failed(std::string message);

// Consume the Wasmtime object and return its message.
std::string take_error_message(wasmtime_error_t* error);
std::string take_trap_message(wasm_trap_t* trap);

CanonicalTrapCode classify_message(const std::string& message);

// Consumes `error` and `trap` (either may be null) and throws the matching ComponentTrapError.
[[noreturn]] void throw_failure(wasmtime_error_t* error, wasm_trap_t* trap);

struct EngineHolder {
    wasm_engine_t* engine = nullptr;
    ~EngineHolder() {
        if (engine) wasm_engine_delete(engine);
    }
};

struct StoreDeleter {
    void operator()(wasmtime_store_t* store) const { wasmtime_store_delete(store); }
};

// simd, stack bytes, fuel metering: the profile fields that change how an engine is configured.
using EngineKey = std::tuple<bool, std::int32_t, bool>;

EngineKey engine_key_for(const ExecutionProfile& profile);

// The deterministic engine configuration: Cranelift NaN canonicalization, no relaxed SIMD, stack cap, fuel.
std::shared_ptr<EngineHolder> make_engine(const ExecutionProfile& profile, bool component_model);

// A store limited by the profile's memory and table caps, with the per-call fuel loaded.
struct StoreSetup {
    std::unique_ptr<wasmtime_store_t, StoreDeleter> store;
    wasmtime_context_t* context = nullptr;
};

// Returns a failure message on error.
std::optional<LifecycleFailure> make_store(const EngineHolder& engine, const ExecutionProfile& profile, StoreSetup& out);

// Reloads the per-call fuel (a no-op without a fuel limit).
void refill_fuel(wasmtime_context_t* context, const ExecutionProfile& profile);

} // namespace wgq::wtime
