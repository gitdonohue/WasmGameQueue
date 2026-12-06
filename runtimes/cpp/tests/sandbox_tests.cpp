#include <string>

#include "check.hpp"
#include "wgq/sequencer.hpp"
#include "wgq/wasmtime_sandbox.hpp"
#include "wgq/wire.hpp"

using namespace wgq;

// Hand-assembled "component" with a single core module that exports everything the sandbox needs:
// `describe` executes `unreachable`, `step-next-event` loops forever and all other exports do nothing.
// It exercises the trap paths without needing a game logic toolchain.
namespace {

using Bytes = std::vector<std::uint8_t>;

void append(Bytes& out, const Bytes& more) { out.insert(out.end(), more.begin(), more.end()); }

Bytes leb(std::uint32_t value) {
    Bytes out;
    do {
        std::uint8_t byte = value & 0x7f;
        value >>= 7;
        if (value != 0) byte |= 0x80;
        out.push_back(byte);
    } while (value != 0);
    return out;
}

Bytes name(const std::string& text) {
    Bytes out = leb(static_cast<std::uint32_t>(text.size()));
    out.insert(out.end(), text.begin(), text.end());
    return out;
}

Bytes section(std::uint8_t id, const Bytes& content) {
    Bytes out = {id};
    append(out, leb(static_cast<std::uint32_t>(content.size())));
    append(out, content);
    return out;
}

Bytes trapping_component() {
    const std::string interface = "wasm-game-queue:core/guest-logic@0.1.0#";
    const char* exports[] = {"describe",     "init-session",  "apply-static-data", "remove-static-data", "step-next-event",
                             "apply-command", "compute-state-hash", "export-state", "import-state",       "migrate-state"};
    // Function indices: 0 cabi_realloc, 1 describe, 2 step-next-event, 3.. the rest.
    std::uint32_t next_index = 3;
    auto function_index = [&next_index](const std::string& export_name) -> std::uint32_t {
        if (export_name == "describe") return 1;
        if (export_name == "step-next-event") return 2;
        return next_index++;
    };

    Bytes types;
    append(types, {0x04});
    append(types, {0x60, 0x00, 0x01, 0x7f});                                     // t0: () -> i32
    append(types, {0x60, 0x01, 0x7e, 0x01, 0x7f});                               // t1: (i64) -> i32
    append(types, {0x60, 0x04, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f});             // t2: (i32 x4) -> i32
    append(types, {0x60, 0x00, 0x00});                                           // t3: () -> ()

    Bytes functions = {0x0b, 0x02, 0x00, 0x01, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03};

    Bytes exported;
    append(exported, leb(12));
    append(exported, name("memory"));
    append(exported, {0x02, 0x00});
    append(exported, name("cabi_realloc"));
    append(exported, {0x00, 0x00});
    for (const char* e : exports) {
        append(exported, name(interface + e));
        exported.push_back(0x00);
        append(exported, leb(function_index(e)));
    }

    Bytes code;
    append(code, {0x0b});
    append(code, {0x05, 0x00, 0x41, 0x80, 0x20, 0x0b});                            // cabi_realloc: i32.const 4096
    append(code, {0x03, 0x00, 0x00, 0x0b});                                        // describe: unreachable
    append(code, {0x09, 0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x41, 0x00, 0x0b});    // step-next-event: loop forever
    for (int i = 0; i < 8; ++i) append(code, {0x02, 0x00, 0x0b});

    Bytes module = {0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00};
    append(module, section(1, types));
    append(module, section(3, functions));
    append(module, section(5, {0x01, 0x00, 0x01}));
    append(module, section(7, exported));
    append(module, section(10, code));

    Bytes component = {0x00, 'a', 's', 'm', 0x0d, 0x00, 0x01, 0x00};
    append(component, section(1, module));
    return component;
}

} // namespace

TEST("sandbox maps guest traps to canonical trap codes") {
    WasmtimeCoreModuleSandboxFactory factory;
    ExecutionProfile profile;
    profile.fuel_per_call = 100'000;

    Bytes component = trapping_component();
    auto created = factory.create_instance(component, profile);
    CHECK(created.is_ok());
    auto& instance = created.value();

    bool unreachable = false;
    try {
        instance->describe();
    } catch (const ComponentTrapError& e) {
        unreachable = e.trap_code == CanonicalTrapCode::Unreachable;
    }
    CHECK(unreachable);

    bool out_of_fuel = false;
    try {
        instance->step_next_event(5);
    } catch (const ComponentTrapError& e) {
        out_of_fuel = e.trap_code == CanonicalTrapCode::OutOfFuel;
    }
    CHECK(out_of_fuel);
}

TEST("sandbox rejects components it cannot host") {
    WasmtimeCoreModuleSandboxFactory factory;
    ExecutionProfile profile;

    Bytes not_wasm = {1, 2, 3, 4, 5, 6, 7, 8};
    CHECK_EQ(factory.create_instance(not_wasm, profile).error().code, "InvalidWasmMagic");

    // A core module without the guest-logic exports is not a game component.
    Bytes empty_component = {0x00, 'a', 's', 'm', 0x0d, 0x00, 0x01, 0x00};
    CHECK_EQ(factory.create_instance(empty_component, profile).error().code, "ComponentInstantiationFailed");

    Bytes two_modules = trapping_component();
    Bytes second = {0x01, 0x08, 0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00};
    append(two_modules, second);
    CHECK_EQ(factory.create_instance(two_modules, profile).error().code, "ComponentInstantiationFailed");
}

TEST("a trapping guest faults the sequencer with a trap response") {
    auto store = std::make_shared<ContentAddressedArtifactStore>(true);
    Sha256Digest digest = store->register_logic_component(trapping_component(), true);
    QueueSequencer sequencer(store, std::make_shared<WasmtimeCoreModuleSandboxFactory>());

    CHECK(sequencer.process_command({0, 0, InitSessionCmd{"s", 1, ExecutionProfile{}, StructuredValue::empty()}}).status ==
          OutcomeStatus::Applied);
    ResponseEnvelope response = sequencer.process_command({1, 0, LoadLogicCmd{digest}});
    CHECK(response.status == OutcomeStatus::TrapFault);
    CHECK(std::get<TrapFaultPayload>(response.payload).trap_code == CanonicalTrapCode::Unreachable);
    CHECK(sequencer.state() == SequencerState::Faulted);

    // Every later command is answered with a deterministic fault.
    ResponseEnvelope later = sequencer.process_command({2, 1, AdvanceClockCmd{}});
    CHECK(later.status == OutcomeStatus::LifecycleFault);
    CHECK_EQ(std::get<LifecycleFaultPayload>(later.payload).failure.code, "SessionFaulted");
}

TEST("native component sandbox rejects what it cannot instantiate") {
    WasmtimeComponentSandboxFactory factory;
    ExecutionProfile profile;

    Bytes not_wasm = {1, 2, 3, 4, 5, 6, 7, 8};
    CHECK_EQ(factory.create_instance(not_wasm, profile).error().code, "InvalidWasmMagic");

    // Passes the deterministic validator but is not a well-formed component.
    CHECK_EQ(factory.create_instance(trapping_component(), profile).error().code, "ComponentInstantiationFailed");
}