# WasmGameQueue C++ runtime (`runtimes/cpp`)

A native **C++20** host runtime for WasmGameQueue. It is a port of the [Rust runtime](../rust/Cargo.toml) with the same wire formats, the same Next-Event Horizon sequencer and the same deterministic hashing, so a session recorded by any runtime replays on any other and yields the identical transcript. It is a small static library (`wgq::runtime`) with no dependency but the Wasmtime C API.

```
include/wgq/    public headers
src/            implementation (canonical_abi.*, wit_types.* are private)
tests/          unit and end-to-end tests (27 cases)
scripts/        dev-env.ps1, fetch-deps.ps1, fetch-deps.sh
```

## What is in the box

| Subsystem ([architecture §3.1](../../docs/architecture.md)) | C++ |
| --- | --- |
| 1. Queue frame decoder and value validator | `wire.hpp` (`WireCodec`, `BinaryReader`/`BinaryWriter`), `protocol.hpp` (`StructuredValue::validate_canonical`) |
| 2. Queue sequencer | `sequencer.hpp` (`QueueSequencer`): lifecycle state machine, next-event fast-forward, all ten commands, `capture_snapshot` / `resume_from_snapshot`, static data lookups |
| 3. Artifact resolver and catalog | `artifacts.hpp` (`ContentAddressedArtifactStore`, `ArtifactCatalog` reading `catalog.json` with SHA-256 verification) |
| 4. WASM component sandbox | `wasmtime_sandbox.hpp` (`WasmtimeComponentSandboxFactory`), `sandbox.hpp` (`WasmDeterministicValidator`) |
| 5. Snapshot and lineage manager | `WGQS` envelopes, `CanonicalHasher::compute_snapshot_digest` |
| 6. Transcript hasher and response emitter | `CanonicalHasher`, `QueueSequencer::emit_response` |

Wire formats `WGQI` (with bundled artifacts), `WGQO` and `WGQS`, the domain-separated SHA-256 hashing of [§6.4](../../docs/architecture.md) and the `.wgqi` replay archives are byte-for-byte compatible with the Rust and .NET runtimes.

### The sandboxes

Two Wasmtime-based implementations of `GameComponentSandboxFactory` share the same Canonical ABI type descriptions (`src/wit_types.cpp`) and are checked against each other:

- **`WasmtimeComponentSandboxFactory`** (the default) uses the Component Model support of the Wasmtime C API (`wasmtime_component_*`). The component is validated with `WasmDeterministicValidator` (no WASI or host imports, no shared memory, no memory64), compiled once per factory, instantiated with an empty linker, and the `guest-logic` exports are called with Wasmtime's component values. Any valid component runs, including ones made of several core modules, such as `termfarm2`'s C# NativeAOT-LLVM logic.
- **`WasmtimeCoreModuleSandboxFactory`** instantiates the component's single core module and implements the Canonical ABI on the host (`src/canonical_abi.cpp`: lowering with `cabi_realloc`, lifting from memory, `cabi_post_*`), the same approach as the [browser runtime](../web/README.md). It is an independent implementation for cross-checking, and for Wasmtime builds without Component Model support. Components with adapter or stub modules are rejected with `ComponentInstantiationFailed`.

Both enforce the execution profile with Wasmtime: Cranelift NaN canonicalization, `fuel_per_call`, `max_wasm_stack_bytes`, linear memory and table caps, relaxed SIMD off. Wasmtime traps map to the canonical trap codes of the protocol (the component sandbox classifies by message, because the C API does not expose a trap code for component calls). Guests that initialize a managed runtime in their first call, like the C# one, need a larger `fuel_per_call` than Rust guests (the termfarm2 clients use 200 million).

Gap compared with the Rust runtime:

- **No HMAC signing layer yet.** Signed anchors, receipts and catalog signatures (`WGQH`, `ValidationAuthority`, [§5.6](../../docs/architecture.md)) are not ported. Plain server-side replay (`process_queue` over a trusted catalog) is.
## Conformance with the Rust runtime

`tests/termfarm_tests.cpp` replays a fixed TermFarm session and asserts the per-command state digests and the final transcript hash recorded from the Rust runtime (`cargo run --release -p termfarm-client --example golden` in `examples/termfarm/frontend/rust`). Equal values prove that both hosts lower, lift, run and hash identically. Both sandboxes must reproduce those values. The same suite replays a session on an independent sequencer, restores it from a snapshot, hosts the multi-module 	ermfarm2 component, and hosts a hand-assembled module to check trap and fuel handling.

## Build

Requirements: a C++20 compiler (MSVC 19.3x, GCC 13+, Clang 16+ with a C++20 standard library that has `<format>`), CMake 3.21+, and the Wasmtime C API.

```powershell
pwsh runtimes/cpp/scripts/fetch-deps.ps1          # or: runtimes/cpp/scripts/fetch-deps.sh
cmake -S runtimes/cpp -B runtimes/cpp/build -DCMAKE_BUILD_TYPE=Release
cmake --build runtimes/cpp/build --config Release
ctest --test-dir runtimes/cpp/build -C Release --output-on-failure
```

`fetch-deps` downloads the prebuilt Wasmtime C API for this platform (default `v51.0.0`, the version the Rust runtime uses) and `termbox2.h` into `runtimes/cpp/third_party/` (git-ignored). To use another copy, pass `-DWGQ_WASMTIME_DIR=<extracted c-api release>`.

On Windows, `scripts/dev-env.ps1` (`. runtimes/cpp/scripts/dev-env.ps1`) puts MSVC and CMake on `PATH` of a plain PowerShell session. `wasmtime.dll` is copied next to the executables that link the runtime (`wgq_copy_runtime_dlls`). On Linux and macOS the static `libwasmtime.a` is linked.

## Use

```cmake
add_subdirectory(runtimes/cpp)
target_link_libraries(my_game PRIVATE wgq::runtime)
```

```cpp
#include "wgq/artifacts.hpp"
#include "wgq/sequencer.hpp"
#include "wgq/wasmtime_sandbox.hpp"

using namespace wgq;

auto catalog = ArtifactCatalog::load_from_directory("examples/termfarm/artifacts");
QueueSequencer sequencer(catalog.create_artifact_store(/*enforce_trusted_catalog=*/true, /*mark_trusted=*/true),
                         std::make_shared<WasmtimeComponentSandboxFactory>());

auto send = [&](std::uint64_t tick, QueueCommandPayload command) {
    return sequencer.process_command({sequencer.expected_sequence(), tick, std::move(command)});
};
send(0, InitSessionCmd{"session-1", /*seed=*/42, ExecutionProfile{}, StructuredValue::empty()});
send(0, LoadLogicCmd{catalog.logic.digest});
for (auto& load : catalog.create_bootstrap_static_data_commands()) send(0, load);

ResponseEnvelope response = send(10, DomainCmd{std::string("farmer"), "farm.inspect", StructuredValue::empty()});
// response.status, response.payload, response.next_event_tick, sequencer.rolling_transcript_digest() ...
```

Errors follow the protocol's three tiers: domain rejections and lifecycle failures come back as `Result` values and response envelopes, and a guest trap is a `ComponentTrapError` exception inside the sandbox that the sequencer turns into a `TrapFault` response.

## Example

[`examples/termfarm/frontend/cpp`](../../examples/termfarm/frontend/cpp) is a TermFarm front-end on this runtime: a game-data-free session controller plus a [termbox2](https://github.com/termbox/termbox2) TUI.
