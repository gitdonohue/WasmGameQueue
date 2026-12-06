#pragma once

#include <memory>

#include "wgq/sandbox.hpp"

namespace wgq {

// The native Wasmtime sandbox, built on the Wasmtime C API's Component Model support. It instantiates
// the component with an empty linker (the world has no host imports) and calls the `guest-logic`
// exports through Wasmtime's component values, so any valid component runs, including ones made of
// several core modules or composed from other components. The execution profile is enforced with
// Wasmtime: Cranelift NaN canonicalization, `fuel_per_call`, `max_wasm_stack_bytes`, the linear memory
// and table caps and relaxed SIMD off. Engines and compiled components are cached per factory.
class WasmtimeComponentSandboxFactory : public GameComponentSandboxFactory {
public:
    WasmtimeComponentSandboxFactory();
    ~WasmtimeComponentSandboxFactory() override;

    Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>
    create_instance(std::span<const std::uint8_t> component_bytes, const ExecutionProfile& profile) override;

private:
    struct Cache;
    std::unique_ptr<Cache> cache_;
};

// An alternative Wasmtime sandbox that instantiates the component's single core module and implements
// the Canonical ABI on the host side (lowering with `cabi_realloc`, lifting results, running
// `cabi_post_*`), the way the browser runtime does. It exists as an independent implementation to
// cross-check the native one, and for Wasmtime builds without Component Model support. Components
// made of several core modules are rejected with `ComponentInstantiationFailed`.
class WasmtimeCoreModuleSandboxFactory : public GameComponentSandboxFactory {
public:
    WasmtimeCoreModuleSandboxFactory();
    ~WasmtimeCoreModuleSandboxFactory() override;

    Result<std::unique_ptr<GameComponentInstance>, LifecycleFailure>
    create_instance(std::span<const std::uint8_t> component_bytes, const ExecutionProfile& profile) override;

private:
    struct Cache;
    std::unique_ptr<Cache> cache_;
};

} // namespace wgq
