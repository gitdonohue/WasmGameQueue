#include "wasmtime_common.hpp"

#include <algorithm>
#include <cctype>

namespace wgq::wtime {

LifecycleFailure instantiation_failed(std::string message) {
    return {"ComponentInstantiationFailed", std::move(message)};
}

std::string take_error_message(wasmtime_error_t* error) {
    wasm_byte_vec_t message;
    wasmtime_error_message(error, &message);
    std::string text(message.data, message.size);
    wasm_byte_vec_delete(&message);
    wasmtime_error_delete(error);
    return text;
}

std::string take_trap_message(wasm_trap_t* trap) {
    wasm_byte_vec_t message;
    wasm_trap_message(trap, &message);
    std::string text(message.data, message.size);
    wasm_byte_vec_delete(&message);
    return text;
}

namespace {

bool contains(const std::string& haystack, const char* needle) { return haystack.find(needle) != std::string::npos; }

CanonicalTrapCode map_trap_code(wasmtime_trap_code_t code) {
    switch (code) {
    case WASMTIME_TRAP_CODE_STACK_OVERFLOW: return CanonicalTrapCode::StackOverflow;
    case WASMTIME_TRAP_CODE_MEMORY_OUT_OF_BOUNDS: return CanonicalTrapCode::MemoryOutOfBounds;
    case WASMTIME_TRAP_CODE_TABLE_OUT_OF_BOUNDS: return CanonicalTrapCode::TableOutOfBounds;
    case WASMTIME_TRAP_CODE_INDIRECT_CALL_TO_NULL:
    case WASMTIME_TRAP_CODE_BAD_SIGNATURE: return CanonicalTrapCode::IndirectCallFailure;
    case WASMTIME_TRAP_CODE_INTEGER_OVERFLOW: return CanonicalTrapCode::IntegerOverflow;
    case WASMTIME_TRAP_CODE_INTEGER_DIVISION_BY_ZERO: return CanonicalTrapCode::IntegerDivideByZero;
    case WASMTIME_TRAP_CODE_BAD_CONVERSION_TO_INTEGER: return CanonicalTrapCode::BadConversionToInteger;
    case WASMTIME_TRAP_CODE_UNREACHABLE_CODE_REACHED: return CanonicalTrapCode::Unreachable;
    case WASMTIME_TRAP_CODE_OUT_OF_FUEL: return CanonicalTrapCode::OutOfFuel;
    case WASMTIME_TRAP_CODE_STRING_OUT_OF_BOUNDS:
    case WASMTIME_TRAP_CODE_CANNOT_ENTER_COMPONENT: return CanonicalTrapCode::ComponentAbiViolation;
    default: return CanonicalTrapCode::UnknownTrap;
    }
}

} // namespace

CanonicalTrapCode classify_message(const std::string& message) {
    std::string lower = message;
    std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) { return std::tolower(c); });
    if (contains(lower, "all fuel consumed") || contains(lower, "out of fuel")) return CanonicalTrapCode::OutOfFuel;
    if (contains(lower, "unreachable")) return CanonicalTrapCode::Unreachable;
    if (contains(lower, "out of bounds memory")) return CanonicalTrapCode::MemoryOutOfBounds;
    if (contains(lower, "call stack exhausted")) return CanonicalTrapCode::StackOverflow;
    if (contains(lower, "integer divide by zero")) return CanonicalTrapCode::IntegerDivideByZero;
    if (contains(lower, "integer overflow")) return CanonicalTrapCode::IntegerOverflow;
    return CanonicalTrapCode::UnknownTrap;
}

void throw_failure(wasmtime_error_t* error, wasm_trap_t* trap) {
    if (trap) {
        std::string message = take_trap_message(trap);
        wasmtime_trap_code_t code = 0;
        CanonicalTrapCode mapped = wasmtime_trap_code(trap, &code) ? map_trap_code(code) : classify_message(message);
        wasm_trap_delete(trap);
        if (error) wasmtime_error_delete(error);
        throw ComponentTrapError(mapped, message);
    }
    std::string message = take_error_message(error);
    throw ComponentTrapError(classify_message(message), message);
}

EngineKey engine_key_for(const ExecutionProfile& profile) {
    return {profile.enable_simd, profile.max_wasm_stack_bytes, profile.fuel_per_call.has_value()};
}

std::shared_ptr<EngineHolder> make_engine(const ExecutionProfile& profile, bool component_model) {
    wasm_config_t* config = wasm_config_new();
    wasmtime_config_cranelift_nan_canonicalization_set(config, true);
    wasmtime_config_wasm_relaxed_simd_set(config, false);
    wasmtime_config_wasm_simd_set(config, profile.enable_simd);
    wasmtime_config_wasm_bulk_memory_set(config, true);
    wasmtime_config_wasm_multi_value_set(config, true);
    wasmtime_config_wasm_component_model_set(config, component_model);
    if (profile.max_wasm_stack_bytes > 0) {
        wasmtime_config_max_wasm_stack_set(config, static_cast<std::size_t>(profile.max_wasm_stack_bytes));
    }
    wasmtime_config_consume_fuel_set(config, profile.fuel_per_call.has_value());
    auto holder = std::make_shared<EngineHolder>();
    holder->engine = wasm_engine_new_with_config(config);
    return holder;
}

std::optional<LifecycleFailure> make_store(const EngineHolder& engine, const ExecutionProfile& profile, StoreSetup& out) {
    wasmtime_store_t* store = wasmtime_store_new(engine.engine, nullptr, nullptr);
    out.store.reset(store);
    out.context = wasmtime_store_context(store);

    std::int64_t max_memory_bytes =
        static_cast<std::int64_t>(profile.max_linear_memory_pages) * static_cast<std::int64_t>(kWasmPageSizeBytes);
    wasmtime_store_limiter(store, max_memory_bytes, profile.max_table_elements, 16, 16, 4);

    if (profile.fuel_per_call) {
        if (auto* err = wasmtime_context_set_fuel(out.context, *profile.fuel_per_call)) {
            return instantiation_failed(take_error_message(err));
        }
    }
    return std::nullopt;
}

void refill_fuel(wasmtime_context_t* context, const ExecutionProfile& profile) {
    if (!profile.fuel_per_call) return;
    if (auto* err = wasmtime_context_set_fuel(context, *profile.fuel_per_call)) {
        throw ComponentTrapError(CanonicalTrapCode::UnknownTrap, take_error_message(err));
    }
}

} // namespace wgq::wtime
