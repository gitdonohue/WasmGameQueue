#include <cstring>
#include <format>
#include <map>

#include "canonical_abi.hpp"
#include "wasmtime_common.hpp"
#include "wgq/wasmtime_sandbox.hpp"
#include "wgq/wire.hpp"
#include "wit_types.hpp"

namespace wgq {

namespace {

using abi::Ty;
using abi::Val;
using wtime::EngineHolder;
using wtime::EngineKey;
using wtime::instantiation_failed;
using wtime::take_error_message;
using wtime::throw_failure;

constexpr const char* kInterface = "wasm-game-queue:core/guest-logic@0.1.0";

constexpr const char* kRequiredExports[] = {
    "describe",      "init-session", "apply-static-data", "remove-static-data", "step-next-event",
    "apply-command", "compute-state-hash", "export-state", "import-state",      "migrate-state",
};

ComponentTrapError abi_violation(const std::string& message) {
    return ComponentTrapError(CanonicalTrapCode::ComponentAbiViolation, message);
}

// --- Val <-> Wasmtime component values -------------------------------------------------------------

using CVal = wasmtime_component_val_t;

void set_name(wasm_name_t& out, const std::string& text) { wasm_byte_vec_new(&out, text.size(), text.data()); }

// Fills `out`, which must be zero-initialized: on failure `wasmtime_component_val_delete(&out)` releases
// whatever was built so far.
void to_component(const Ty& ty, const Val& val, CVal& out) {
    auto heap_copy = [](const Ty& child_ty, const Val& child_val) {
        CVal child;
        std::memset(&child, 0, sizeof child);
        try {
            to_component(child_ty, child_val, child);
        } catch (...) {
            wasmtime_component_val_delete(&child);
            throw;
        }
        return wasmtime_component_val_new(&child);
    };

    switch (ty.kind) {
    case Ty::Kind::Unit: throw abi_violation("a unit value has no component representation");
    case Ty::Kind::Bool:
        out.kind = WASMTIME_COMPONENT_BOOL;
        out.of.boolean = val.num != 0;
        break;
    case Ty::Kind::U8:
        out.kind = WASMTIME_COMPONENT_U8;
        out.of.u8 = static_cast<std::uint8_t>(val.num);
        break;
    case Ty::Kind::U32:
        out.kind = WASMTIME_COMPONENT_U32;
        out.of.u32 = static_cast<std::uint32_t>(val.num);
        break;
    case Ty::Kind::S32:
        out.kind = WASMTIME_COMPONENT_S32;
        out.of.s32 = static_cast<std::int32_t>(static_cast<std::uint32_t>(val.num));
        break;
    case Ty::Kind::U64:
        out.kind = WASMTIME_COMPONENT_U64;
        out.of.u64 = val.num;
        break;
    case Ty::Kind::S64:
        out.kind = WASMTIME_COMPONENT_S64;
        out.of.s64 = static_cast<std::int64_t>(val.num);
        break;
    case Ty::Kind::F32: {
        out.kind = WASMTIME_COMPONENT_F32;
        std::uint32_t bits = static_cast<std::uint32_t>(val.num);
        std::memcpy(&out.of.f32, &bits, 4);
        break;
    }
    case Ty::Kind::F64:
        out.kind = WASMTIME_COMPONENT_F64;
        std::memcpy(&out.of.f64, &val.num, 8);
        break;
    case Ty::Kind::String:
        out.kind = WASMTIME_COMPONENT_STRING;
        set_name(out.of.string, val.str);
        break;
    case Ty::Kind::List: {
        out.kind = WASMTIME_COMPONENT_LIST;
        const Ty& element = ty.children[0];
        bool is_bytes = element.kind == Ty::Kind::U8;
        std::size_t count = is_bytes ? val.bytes.size() : val.items.size();
        wasmtime_component_vallist_new_uninit(&out.of.list, count);
        std::memset(out.of.list.data, 0, count * sizeof(CVal));
        for (std::size_t i = 0; i < count; ++i) {
            if (is_bytes) {
                out.of.list.data[i].kind = WASMTIME_COMPONENT_U8;
                out.of.list.data[i].of.u8 = val.bytes[i];
            } else {
                to_component(element, val.items[i], out.of.list.data[i]);
            }
        }
        break;
    }
    case Ty::Kind::Record: {
        out.kind = WASMTIME_COMPONENT_RECORD;
        if (ty.names.size() != ty.children.size() || val.items.size() != ty.children.size()) {
            throw abi_violation("a record does not match its type");
        }
        wasmtime_component_valrecord_new_uninit(&out.of.record, ty.children.size());
        std::memset(out.of.record.data, 0, ty.children.size() * sizeof(wasmtime_component_valrecord_entry_t));
        for (std::size_t i = 0; i < ty.children.size(); ++i) {
            set_name(out.of.record.data[i].name, ty.names[i]);
            to_component(ty.children[i], val.items[i], out.of.record.data[i].val);
        }
        break;
    }
    case Ty::Kind::Variant: {
        if (val.disc >= ty.children.size() || ty.names.size() != ty.children.size()) {
            throw abi_violation("a variant does not match its type");
        }
        const Ty& case_ty = ty.children[val.disc];
        bool has_payload = case_ty.kind != Ty::Kind::Unit;
        if (has_payload && !val.has_payload()) throw abi_violation("a variant payload is missing");
        switch (ty.role) {
        case Ty::Role::Enum:
            out.kind = WASMTIME_COMPONENT_ENUM;
            set_name(out.of.enumeration, ty.names[val.disc]);
            break;
        case Ty::Role::Option:
            out.kind = WASMTIME_COMPONENT_OPTION;
            out.of.option = val.disc == 1 ? heap_copy(case_ty, val.items[0]) : nullptr;
            break;
        case Ty::Role::Result:
            out.kind = WASMTIME_COMPONENT_RESULT;
            out.of.result.is_ok = val.disc == 0;
            out.of.result.val = has_payload ? heap_copy(case_ty, val.items[0]) : nullptr;
            break;
        case Ty::Role::Plain:
            out.kind = WASMTIME_COMPONENT_VARIANT;
            set_name(out.of.variant.discriminant, ty.names[val.disc]);
            out.of.variant.val = has_payload ? heap_copy(case_ty, val.items[0]) : nullptr;
            break;
        }
        break;
    }
    }
}

void expect_kind(const CVal& v, wasmtime_component_valkind_t kind, const char* what) {
    if (v.kind != kind) throw abi_violation(std::string("the guest returned a value of the wrong kind (expected ") + what + ")");
}

std::uint32_t case_index(const Ty& ty, const wasm_name_t& name) {
    std::string_view wanted(name.data, name.size);
    for (std::size_t i = 0; i < ty.names.size(); ++i) {
        if (ty.names[i] == wanted) return static_cast<std::uint32_t>(i);
    }
    throw abi_violation(std::format("the guest returned an unknown case '{}'", wanted));
}

Val from_component(const Ty& ty, const CVal& v) {
    switch (ty.kind) {
    case Ty::Kind::Unit: return {};
    case Ty::Kind::Bool: expect_kind(v, WASMTIME_COMPONENT_BOOL, "bool"); return Val::boolean(v.of.boolean);
    case Ty::Kind::U8: expect_kind(v, WASMTIME_COMPONENT_U8, "u8"); return Val::number(v.of.u8);
    case Ty::Kind::U32: expect_kind(v, WASMTIME_COMPONENT_U32, "u32"); return Val::number(v.of.u32);
    case Ty::Kind::S32: expect_kind(v, WASMTIME_COMPONENT_S32, "s32"); return Val::number(static_cast<std::uint32_t>(v.of.s32));
    case Ty::Kind::U64: expect_kind(v, WASMTIME_COMPONENT_U64, "u64"); return Val::number(v.of.u64);
    case Ty::Kind::S64: expect_kind(v, WASMTIME_COMPONENT_S64, "s64"); return Val::number(static_cast<std::uint64_t>(v.of.s64));
    case Ty::Kind::F32: {
        expect_kind(v, WASMTIME_COMPONENT_F32, "f32");
        std::uint32_t bits;
        std::memcpy(&bits, &v.of.f32, 4);
        return Val::number(bits);
    }
    case Ty::Kind::F64: {
        expect_kind(v, WASMTIME_COMPONENT_F64, "f64");
        std::uint64_t bits;
        std::memcpy(&bits, &v.of.f64, 8);
        return Val::number(bits);
    }
    case Ty::Kind::String:
        expect_kind(v, WASMTIME_COMPONENT_STRING, "string");
        return Val::string(std::string(v.of.string.data, v.of.string.size));
    case Ty::Kind::List: {
        expect_kind(v, WASMTIME_COMPONENT_LIST, "list");
        const Ty& element = ty.children[0];
        if (element.kind == Ty::Kind::U8) {
            std::vector<std::uint8_t> bytes;
            bytes.reserve(v.of.list.size);
            for (std::size_t i = 0; i < v.of.list.size; ++i) {
                expect_kind(v.of.list.data[i], WASMTIME_COMPONENT_U8, "u8");
                bytes.push_back(v.of.list.data[i].of.u8);
            }
            return Val::blob(std::move(bytes));
        }
        std::vector<Val> items;
        items.reserve(v.of.list.size);
        for (std::size_t i = 0; i < v.of.list.size; ++i) items.push_back(from_component(element, v.of.list.data[i]));
        return Val::list(std::move(items));
    }
    case Ty::Kind::Record: {
        expect_kind(v, WASMTIME_COMPONENT_RECORD, "record");
        if (v.of.record.size != ty.children.size()) throw abi_violation("the guest returned a record with the wrong arity");
        std::vector<Val> fields;
        for (std::size_t i = 0; i < ty.children.size(); ++i) fields.push_back(from_component(ty.children[i], v.of.record.data[i].val));
        return Val::record(std::move(fields));
    }
    case Ty::Kind::Variant: {
        switch (ty.role) {
        case Ty::Role::Enum:
            expect_kind(v, WASMTIME_COMPONENT_ENUM, "enum");
            return Val::unit_case(case_index(ty, v.of.enumeration));
        case Ty::Role::Option:
            expect_kind(v, WASMTIME_COMPONENT_OPTION, "option");
            if (!v.of.option) return Val::unit_case(0);
            return Val::case_of(1, from_component(ty.children[1], *v.of.option));
        case Ty::Role::Result: {
            expect_kind(v, WASMTIME_COMPONENT_RESULT, "result");
            std::uint32_t disc = v.of.result.is_ok ? 0 : 1;
            const Ty& case_ty = ty.children[disc];
            if (case_ty.kind == Ty::Kind::Unit || !v.of.result.val) return Val::unit_case(disc);
            return Val::case_of(disc, from_component(case_ty, *v.of.result.val));
        }
        case Ty::Role::Plain: {
            expect_kind(v, WASMTIME_COMPONENT_VARIANT, "variant");
            std::uint32_t disc = case_index(ty, v.of.variant.discriminant);
            const Ty& case_ty = ty.children[disc];
            if (case_ty.kind == Ty::Kind::Unit) return Val::unit_case(disc);
            if (!v.of.variant.val) throw abi_violation("the guest returned a variant without its payload");
            return Val::case_of(disc, from_component(case_ty, *v.of.variant.val));
        }
        }
    }
    }
    throw abi_violation("unknown type");
}

// --- Component holder and instance -------------------------------------------------------------------

struct ComponentHolder {
    std::shared_ptr<EngineHolder> engine;
    wasmtime_component_t* component = nullptr;
    ~ComponentHolder() {
        if (component) wasmtime_component_delete(component);
    }
};

class Instance final : public GameComponentInstance {
public:
    Instance(std::shared_ptr<ComponentHolder> component, const ExecutionProfile& profile)
        : component_(std::move(component)), profile_(profile) {}

    std::optional<LifecycleFailure> initialize() {
        wtime::StoreSetup setup;
        if (auto failure = wtime::make_store(*component_->engine, profile_, setup)) return failure;
        store_ = std::move(setup.store);
        ctx_ = setup.context;

        // The world has no host imports, so an empty linker suffices (type-only imports need no definitions).
        wasmtime_component_linker_t* linker = wasmtime_component_linker_new(component_->engine->engine);
        wasmtime_component_instance_t instance;
        wasmtime_error_t* err = wasmtime_component_linker_instantiate(linker, ctx_, component_->component, &instance);
        wasmtime_component_linker_delete(linker);
        if (err) return instantiation_failed(take_error_message(err));

        wasmtime_component_export_index_t* interface =
            wasmtime_component_get_export_index(component_->component, nullptr, kInterface, std::strlen(kInterface));
        if (!interface) return instantiation_failed(std::format("The component does not export {}.", kInterface));

        std::optional<LifecycleFailure> failure;
        for (const char* name : kRequiredExports) {
            wasmtime_component_export_index_t* index =
                wasmtime_component_get_export_index(component_->component, interface, name, std::strlen(name));
            wasmtime_component_func_t func{};
            bool found = index && wasmtime_component_instance_get_func(&instance, ctx_, index, &func);
            if (index) wasmtime_component_export_index_delete(index);
            if (!found) {
                failure = instantiation_failed(std::format("The component does not export {}#{}.", kInterface, name));
                break;
            }
            funcs_[name] = func;
        }
        wasmtime_component_export_index_delete(interface);
        return failure;
    }

    ComponentDescriptor describe() override { return wit::from_descriptor(call("describe", {}, wit::component_descriptor())); }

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

    // Releases the component values on every exit path.
    struct ValArray {
        std::vector<CVal> values;
        explicit ValArray(std::size_t count) : values(count) { std::memset(values.data(), 0, count * sizeof(CVal)); }
        ~ValArray() {
            for (CVal& v : values) wasmtime_component_val_delete(&v);
        }
    };

    Val call(const char* name, const std::vector<Param>& params, const Ty& result) {
        auto it = funcs_.find(name);
        if (it == funcs_.end()) throw abi_violation(std::format("missing export {}#{}", kInterface, name));
        wtime::refill_fuel(ctx_, profile_);

        ValArray args(params.size());
        try {
            for (std::size_t i = 0; i < params.size(); ++i) to_component(params[i].first, params[i].second, args.values[i]);
        } catch (const ComponentTrapError& e) {
            throw abi_violation(std::format("lowering {} arguments: {}", name, e.what()));
        }

        ValArray results(1);
        if (auto* err = wasmtime_component_func_call(&it->second, ctx_, args.values.data(), args.values.size(),
                                                     results.values.data(), results.values.size())) {
            throw_failure(err, nullptr);
        }

        Val lifted = from_component(result, results.values[0]);

        if (auto* err = wasmtime_component_func_post_return(&it->second, ctx_)) throw_failure(err, nullptr);
        return lifted;
    }

    Result<EventSchedule, LifecycleFailure> call_schedule(const char* name, const std::vector<Param>& params) {
        using R = Result<EventSchedule, LifecycleFailure>;
        Val v = call(name, params, Ty::result(wit::event_schedule(), wit::lifecycle_failure()));
        const Val* payload = nullptr;
        if (wit::split_result(v, payload)) return R::ok(wit::from_schedule(*payload));
        return R::err(wit::from_failure(*payload));
    }

    std::shared_ptr<ComponentHolder> component_;
    ExecutionProfile profile_;
    std::unique_ptr<wasmtime_store_t, wtime::StoreDeleter> store_;
    wasmtime_context_t* ctx_ = nullptr;
    std::map<std::string, wasmtime_component_func_t, std::less<>> funcs_;
};

} // namespace

struct WasmtimeComponentSandboxFactory::Cache {
    std::map<EngineKey, std::shared_ptr<EngineHolder>> engines;
    std::map<std::pair<EngineKey, Sha256Digest>, std::shared_ptr<ComponentHolder>> components;
};

WasmtimeComponentSandboxFactory::WasmtimeComponentSandboxFactory() : cache_(std::make_unique<Cache>()) {}
WasmtimeComponentSandboxFactory::~WasmtimeComponentSandboxFactory() = default;

Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>
WasmtimeComponentSandboxFactory::create_instance(std::span<const std::uint8_t> component_bytes,
                                                 const ExecutionProfile& profile) {
    using R = Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>;

    if (auto failure = WasmDeterministicValidator::validate(component_bytes)) return R::err(std::move(*failure));

    EngineKey engine_key = wtime::engine_key_for(profile);
    std::shared_ptr<EngineHolder>& engine = cache_->engines[engine_key];
    if (!engine) engine = wtime::make_engine(profile, /*component_model=*/true);

    auto key = std::make_pair(engine_key, Sha256Digest::compute(component_bytes));
    std::shared_ptr<ComponentHolder>& holder = cache_->components[key];
    if (!holder) {
        wasmtime_component_t* compiled = nullptr;
        if (auto* err = wasmtime_component_new(engine->engine, component_bytes.data(), component_bytes.size(), &compiled)) {
            cache_->components.erase(key);
            return R::err(instantiation_failed(take_error_message(err)));
        }
        holder = std::make_shared<ComponentHolder>();
        holder->engine = engine;
        holder->component = compiled;
    }

    auto instance = std::make_unique<Instance>(holder, profile);
    if (auto failure = instance->initialize()) return R::err(std::move(*failure));
    return R::ok(std::unique_ptr<GameComponentInstance>(std::move(instance)));
}

} // namespace wgq
