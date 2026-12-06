#include "wgq/wasmtime_sandbox.hpp"

#include <algorithm>
#include <cstring>
#include <format>
#include <map>
#include <tuple>

#include <wasm.h>
#include <wasmtime.h>

#include "canonical_abi.hpp"
#include "wasmtime_common.hpp"
#include "wgq/wire.hpp"
#include "wit_types.hpp"

namespace wgq {

namespace {

using abi::CoreTy;
using abi::CoreVal;
using abi::Ty;
using abi::Val;

constexpr const char* kInterface = "wasm-game-queue:core/guest-logic@0.1.0";

constexpr const char* kRequiredExports[] = {
    "describe",     "init-session",  "apply-static-data", "remove-static-data", "step-next-event",
    "apply-command", "compute-state-hash", "export-state", "import-state",       "migrate-state",
};

using wtime::EngineHolder;
using wtime::EngineKey;
using wtime::instantiation_failed;
using wtime::take_error_message;
using wtime::take_trap_message;
using wtime::throw_failure;

struct ModuleHolder {
    std::shared_ptr<EngineHolder> engine;
    wasmtime_module_t* module = nullptr;
    ~ModuleHolder() {
        if (module) wasmtime_module_delete(module);
    }
};

class Instance final : public GameComponentInstance, private abi::GuestMemory {
public:
    Instance(std::shared_ptr<ModuleHolder> module, const ExecutionProfile& profile)
        : module_(std::move(module)), profile_(profile) {}

    // Instantiates the module and resolves the exports. Returns a failure on error.
    std::optional<LifecycleFailure> initialize() {
        wtime::StoreSetup setup;
        if (auto failure = wtime::make_store(*module_->engine, profile_, setup)) return failure;
        store_ = std::move(setup.store);
        ctx_ = setup.context;

        wasm_trap_t* trap = nullptr;
        wasmtime_instance_t instance;
        if (auto* err = wasmtime_instance_new(ctx_, module_->module, nullptr, 0, &instance, &trap)) {
            return instantiation_failed(take_error_message(err));
        }
        if (trap) {
            std::string message = take_trap_message(trap);
            wasm_trap_delete(trap);
            return instantiation_failed(message);
        }

        wasmtime_extern_t item;
        if (!wasmtime_instance_export_get(ctx_, &instance, "memory", 6, &item) || item.kind != WASMTIME_EXTERN_MEMORY) {
            return instantiation_failed("The core module does not export its memory.");
        }
        memory_ = item.of.memory;

        if (!wasmtime_instance_export_get(ctx_, &instance, "cabi_realloc", 12, &item) || item.kind != WASMTIME_EXTERN_FUNC) {
            return instantiation_failed("The core module does not export cabi_realloc.");
        }
        realloc_ = item.of.func;

        for (const char* name : kRequiredExports) {
            std::string export_name = std::format("{}#{}", kInterface, name);
            if (!wasmtime_instance_export_get(ctx_, &instance, export_name.data(), export_name.size(), &item) ||
                item.kind != WASMTIME_EXTERN_FUNC) {
                return instantiation_failed(std::format("The component does not export {}.", export_name));
            }
            exports_[name] = item.of.func;

            std::string post_name = "cabi_post_" + export_name;
            if (wasmtime_instance_export_get(ctx_, &instance, post_name.data(), post_name.size(), &item) &&
                item.kind == WASMTIME_EXTERN_FUNC) {
                post_exports_[name] = item.of.func;
            }
        }
        return std::nullopt;
    }

    ComponentDescriptor describe() override {
        return wit::from_descriptor(call("describe", {}, wit::component_descriptor()));
    }

    Result<EventSchedule, LifecycleFailure> init_session(const SessionInit& config) override {
        return call_schedule("init-session", {{wit::session_init(), wit::to_session_init(config)}});
    }

    Result<EventSchedule, LifecycleFailure> apply_static_data(LogicalClock clock, const StaticDataPack& pack) override {
        return call_schedule("apply-static-data", {{wit::logical_clock(), wit::to_clock(clock)},
                                                   {wit::static_data_pack(), wit::to_static_data_pack(pack)}});
    }

    Result<EventSchedule, LifecycleFailure> remove_static_data(LogicalClock clock, const std::string& ns) override {
        return call_schedule("remove-static-data",
                             {{wit::logical_clock(), wit::to_clock(clock)}, {Ty::of(Ty::Kind::String), Val::string(ns)}});
    }

    Result<TickOutcome, LifecycleFailure> step_next_event(std::uint64_t tick) override {
        using R = Result<TickOutcome, LifecycleFailure>;
        Val v = call("step-next-event", {{Ty::of(Ty::Kind::U64), Val::number(tick)}},
                     Ty::result(wit::tick_outcome(), wit::lifecycle_failure()));
        const Val* payload = nullptr;
        if (wit::split_result(v, payload)) return R::ok(wit::from_tick_outcome(*payload, profile_.max_value_arena_nodes));
        return R::err(wit::from_failure(*payload));
    }

    Result<CommandOutcome, DomainRejection> apply_command(const DomainCommand& cmd) override {
        using R = Result<CommandOutcome, DomainRejection>;
        Val v = call("apply-command", {{wit::domain_command(), wit::to_domain_command(cmd)}},
                     Ty::result(wit::command_outcome(), wit::domain_rejection()));
        const Val* payload = nullptr;
        if (wit::split_result(v, payload)) return R::ok(wit::from_command_outcome(*payload, profile_.max_value_arena_nodes));
        return R::err(wit::from_rejection(*payload, profile_.max_value_arena_nodes));
    }

    Sha256Digest compute_state_hash() override { return wit::from_digest(call("compute-state-hash", {}, wit::digest())); }

    Result<GuestStateSnapshot, LifecycleFailure> export_state(std::uint64_t tick) override {
        using R = Result<GuestStateSnapshot, LifecycleFailure>;
        Val v = call("export-state", {{Ty::of(Ty::Kind::U64), Val::number(tick)}},
                     Ty::result(wit::state_snapshot(), wit::lifecycle_failure()));
        const Val* payload = nullptr;
        if (wit::split_result(v, payload)) return R::ok(wit::from_snapshot(*payload, profile_.max_value_arena_nodes));
        return R::err(wit::from_failure(*payload));
    }

    Result<EventSchedule, LifecycleFailure> import_state(const GuestStateSnapshot& snapshot) override {
        return call_schedule("import-state", {{wit::state_snapshot(), wit::to_snapshot(snapshot)}});
    }

    Result<EventSchedule, LifecycleFailure> migrate_state(LogicalClock clock, SemVer from_logic_version,
                                                          const GuestStateSnapshot& prior_state,
                                                          const StructuredValue& migration_params) override {
        return call_schedule("migrate-state", {{wit::logical_clock(), wit::to_clock(clock)},
                                               {wit::semver(), wit::to_semver(from_logic_version)},
                                               {wit::state_snapshot(), wit::to_snapshot(prior_state)},
                                               {wit::structured_value(), wit::to_structured_value(migration_params)}});
    }

private:
    using Param = std::pair<Ty, Val>;

    static ComponentTrapError abi_violation(const std::string& message) {
        return ComponentTrapError(CanonicalTrapCode::ComponentAbiViolation, message);
    }

    // GuestMemory --------------------------------------------------------------------------------

    std::uint8_t* memory_data(std::size_t& size) {
        size = wasmtime_memory_data_size(ctx_, &memory_);
        return wasmtime_memory_data(ctx_, &memory_);
    }

    std::uint32_t realloc(std::size_t align, std::size_t size) override {
        wasmtime_val_t args[4] = {};
        args[0].kind = WASMTIME_I32;
        args[1].kind = WASMTIME_I32;
        args[2].kind = WASMTIME_I32;
        args[3].kind = WASMTIME_I32;
        args[2].of.i32 = static_cast<std::int32_t>(align);
        args[3].of.i32 = static_cast<std::int32_t>(size);
        wasmtime_val_t result = {};
        wasm_trap_t* trap = nullptr;
        if (auto* err = wasmtime_func_call(ctx_, &realloc_, args, 4, &result, 1, &trap)) throw_failure(err, trap);
        if (trap) throw_failure(nullptr, trap);
        std::uint32_t ptr = static_cast<std::uint32_t>(result.of.i32);
        if (size > 0 && ptr % align != 0) throw abi_violation(std::format("cabi_realloc returned misaligned pointer {}", ptr));
        return ptr;
    }

    void write(std::uint32_t ptr, const void* data, std::size_t length) override {
        std::size_t memory_size = 0;
        std::uint8_t* memory = memory_data(memory_size);
        if (ptr > memory_size || length > memory_size - ptr) {
            throw abi_violation(std::format("write of {} bytes at {} is out of bounds", length, ptr));
        }
        if (length > 0) std::memcpy(memory + ptr, data, length);
    }

    // Calls -------------------------------------------------------------------------------------

    void refill_fuel() { wtime::refill_fuel(ctx_, profile_); }

    static wasmtime_val_t to_wasmtime(const CoreVal& v) {
        wasmtime_val_t out = {};
        switch (v.ty) {
        case CoreTy::I32:
            out.kind = WASMTIME_I32;
            out.of.i32 = static_cast<std::int32_t>(static_cast<std::uint32_t>(v.bits));
            break;
        case CoreTy::I64:
            out.kind = WASMTIME_I64;
            out.of.i64 = static_cast<std::int64_t>(v.bits);
            break;
        case CoreTy::F32: {
            out.kind = WASMTIME_F32;
            std::uint32_t bits = static_cast<std::uint32_t>(v.bits);
            std::memcpy(&out.of.f32, &bits, 4);
            break;
        }
        case CoreTy::F64:
            out.kind = WASMTIME_F64;
            std::memcpy(&out.of.f64, &v.bits, 8);
            break;
        }
        return out;
    }

    static CoreVal from_wasmtime(const wasmtime_val_t& v, CoreTy want) {
        CoreVal out;
        out.ty = want;
        switch (want) {
        case CoreTy::I32: out.bits = static_cast<std::uint32_t>(v.of.i32); break;
        case CoreTy::I64: out.bits = static_cast<std::uint64_t>(v.of.i64); break;
        case CoreTy::F32: {
            std::uint32_t bits;
            std::memcpy(&bits, &v.of.f32, 4);
            out.bits = bits;
            break;
        }
        case CoreTy::F64: std::memcpy(&out.bits, &v.of.f64, 8); break;
        }
        return out;
    }

    // Calls `guest-logic#name`: lowers `params`, calls the core function, lifts the result and runs the
    // function's `cabi_post_` cleanup.
    Val call(const char* name, const std::vector<Param>& params, const Ty& result) {
        auto func_it = exports_.find(name);
        if (func_it == exports_.end()) throw abi_violation(std::format("missing export {}#{}", kInterface, name));
        refill_fuel();

        std::vector<Ty> param_tys;
        for (const auto& [ty, val] : params) param_tys.push_back(ty);

        std::vector<CoreVal> flat;
        try {
            if (abi::flatten_all(param_tys).size() > abi::kMaxFlatParams) {
                Ty tuple = Ty::record(param_tys);
                std::vector<Val> values;
                for (const auto& [ty, val] : params) values.push_back(val);
                std::uint32_t ptr = realloc(abi::alignment(tuple), abi::size(tuple));
                abi::store(*this, tuple, Val::record(std::move(values)), ptr);
                flat.push_back({CoreTy::I32, ptr});
            } else {
                for (const auto& [ty, val] : params) abi::lower_flat(*this, ty, val, flat);
            }
        } catch (const abi::AbiError& e) {
            throw abi_violation(std::format("lowering {} arguments: {}", name, e.what()));
        }

        std::vector<wasmtime_val_t> args;
        for (const CoreVal& v : flat) args.push_back(to_wasmtime(v));

        std::vector<CoreTy> result_flat = abi::flatten_all({result});
        bool by_memory = result_flat.size() > abi::kMaxFlatResults;
        wasmtime_val_t raw = {};
        std::size_t result_count = result_flat.empty() ? 0 : 1;
        wasm_trap_t* trap = nullptr;
        if (auto* err = wasmtime_func_call(ctx_, &func_it->second, args.data(), args.size(), &raw, result_count, &trap)) {
            throw_failure(err, trap);
        }
        if (trap) throw_failure(nullptr, trap);

        Val lifted;
        try {
            if (by_memory) {
                std::uint32_t ptr = static_cast<std::uint32_t>(raw.of.i32);
                std::size_t memory_size = 0;
                const std::uint8_t* memory = memory_data(memory_size);
                lifted = abi::load(memory, memory_size, result, ptr);
            } else if (!result_flat.empty()) {
                lifted = abi::lift_flat_single(result, from_wasmtime(raw, result_flat[0]));
            }
        } catch (const abi::AbiError& e) {
            throw abi_violation(std::format("lifting {} result: {}", name, e.what()));
        }

        auto post_it = post_exports_.find(name);
        if (post_it != post_exports_.end()) {
            wasmtime_val_t post_arg = raw;
            wasm_trap_t* post_trap = nullptr;
            if (auto* err = wasmtime_func_call(ctx_, &post_it->second, &post_arg, result_count, nullptr, 0, &post_trap)) {
                throw_failure(err, post_trap);
            }
            if (post_trap) throw_failure(nullptr, post_trap);
        }
        return lifted;
    }

    Result<EventSchedule, LifecycleFailure> call_schedule(const char* name, const std::vector<Param>& params) {
        using R = Result<EventSchedule, LifecycleFailure>;
        Val v = call(name, params, Ty::result(wit::event_schedule(), wit::lifecycle_failure()));
        const Val* payload = nullptr;
        if (wit::split_result(v, payload)) return R::ok(wit::from_schedule(*payload));
        return R::err(wit::from_failure(*payload));
    }

    std::shared_ptr<ModuleHolder> module_;
    ExecutionProfile profile_;
    std::unique_ptr<wasmtime_store_t, wtime::StoreDeleter> store_;
    wasmtime_context_t* ctx_ = nullptr;
    wasmtime_memory_t memory_{};
    wasmtime_func_t realloc_{};
    std::map<std::string, wasmtime_func_t, std::less<>> exports_;
    std::map<std::string, wasmtime_func_t, std::less<>> post_exports_;
};

} // namespace

struct WasmtimeCoreModuleSandboxFactory::Cache {
    std::map<EngineKey, std::shared_ptr<EngineHolder>> engines;
    std::map<std::pair<EngineKey, Sha256Digest>, std::shared_ptr<ModuleHolder>> modules;
};

WasmtimeCoreModuleSandboxFactory::WasmtimeCoreModuleSandboxFactory() : cache_(std::make_unique<Cache>()) {}
WasmtimeCoreModuleSandboxFactory::~WasmtimeCoreModuleSandboxFactory() = default;

Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>
WasmtimeCoreModuleSandboxFactory::create_instance(std::span<const std::uint8_t> component_bytes,
                                                 const ExecutionProfile& profile) {
    using R = Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>;

    if (auto failure = WasmDeterministicValidator::validate(component_bytes)) return R::err(std::move(*failure));

    auto modules = extract_core_modules(component_bytes);
    if (modules.is_err()) return R::err(std::move(modules.error()));
    if (modules.value().size() != 1) {
        return R::err(instantiation_failed(std::format(
            "The sandbox needs a component with exactly one core module (found {}).", modules.value().size())));
    }
    std::span<const std::uint8_t> module_bytes = modules.value()[0];

    EngineKey engine_key = wtime::engine_key_for(profile);
    std::shared_ptr<EngineHolder>& engine = cache_->engines[engine_key];
    if (!engine) engine = wtime::make_engine(profile, /*component_model=*/false);

    auto module_key = std::make_pair(engine_key, Sha256Digest::compute(module_bytes));
    std::shared_ptr<ModuleHolder>& module = cache_->modules[module_key];
    if (!module) {
        wasmtime_module_t* compiled = nullptr;
        if (auto* err = wasmtime_module_new(engine->engine, module_bytes.data(), module_bytes.size(), &compiled)) {
            cache_->modules.erase(module_key);
            return R::err(instantiation_failed(take_error_message(err)));
        }
        module = std::make_shared<ModuleHolder>();
        module->engine = engine;
        module->module = compiled;

        wasm_importtype_vec_t imports;
        wasmtime_module_imports(compiled, &imports);
        bool has_imports = imports.size != 0;
        wasm_importtype_vec_delete(&imports);
        if (has_imports) {
            cache_->modules.erase(module_key);
            return R::err({"ForbiddenImport",
                           "The game logic core module imports host functions; only zero-import components can run."});
        }
    }

    auto instance = std::make_unique<Instance>(module, profile);
    if (auto failure = instance->initialize()) return R::err(std::move(*failure));
    return R::ok(std::unique_ptr<GameComponentInstance>(std::move(instance)));
}

} // namespace wgq
