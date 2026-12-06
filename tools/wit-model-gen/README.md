# wit-model-gen

Generates typed codecs for a game's data model from a WIT file, so game data that crosses the
`wasm-game-queue:core` boundary inside `structured-value` arenas (command payloads, domain events,
command responses, static data packs) is written once and shared by the guest and every client.

The model WIT is **not** exported by the component and does not change `wit/game-queue.wit`: hosts,
the queue, recordings and replay stay game-agnostic. The generator only replaces hand-written
`structured-value` building and reading code.

```powershell
cargo run --release --manifest-path tools/wit-model-gen/Cargo.toml -- model.wit `
    --rust client/src/model.generated.rs --rust-protocol wasm_game_queue_runtime::protocol `
    --rust-guest logic/src/model.generated.rs `
    --csharp-guest logic/Model.generated.cs --guest-namespace MyGame.Logic.Model `
    --csharp-host Model.generated.cs --host-namespace MyGame.Model `
    --cpp model.generated.hpp --cpp-namespace mygame::model
```

Add `--check` to fail instead of writing when a generated file is out of date. See
[`examples/termfarm/model`](../../examples/termfarm/model) (Rust guest) and
[`examples/termfarm2/model`](../../examples/termfarm2/model) (C# guest) for complete examples
(`generate.ps1`).

| Output | Built on | Used by |
| --- | --- | --- |
| `--rust` | `StructuredValue` / `ValueTree` of `wasm-game-queue-protocol` | Rust clients and tools such as data packagers |
| `--rust-guest` | `VTree` / `ArenaView` and the wit-bindgen types of `runtimes/rust/crates/guest` | Rust guest components |
| `--csharp-guest` | `VTree` / `ArenaView` of `runtimes/dotnet/guest/WasmGameQueue.Guest` and the wit-bindgen types | C# guest components (also builds in-process) |
| `--csharp-host` | `StructuredValue` / `StructuredValueBuilder` of `WasmGameQueue.Protocol` | .NET clients, static data packagers |
| `--cpp` | `wgq::StructuredValue` / `wgq::ValueTree` of the C++20 runtime (`runtimes/cpp`) | C++ clients and tools. One self-contained header: records become structs with `to_value_tree()` / `decode()`, variants become classes with a case factory per case, `kind()`, `payload()`, `decode(kind, payload)` and `as_<case>()` accessors, and decoding failures throw `ModelError` |

## Encoding rules

| WIT | `structured-value` |
| --- | --- |
| `record` | `mapping`; keys are the field names in `snake_case`, sorted by UTF-8 bytes |
| `option<T>` field | the key is omitted when absent |
| `list<T>` | `sequence` |
| `bool`, `u32`, `u64`, `s32`, `s64`, `f64`, `string` | the matching `scalar-value` (NaN canonicalized) |
| top-level `variant` | a `command-kind` / `event-kind` string plus a payload, not a node |

A variant case maps to a kind string by replacing the first `-` of its name with `.`
(`farm-buy-plot` -> `"farm.buy-plot"`). A case without a payload, or whose payload record encodes
to a mapping without fields, is sent as the empty value. Decoding reads the empty value as a
mapping without fields, so all-optional records decode from it.

Decoding fails with a `ModelError` when a required field is missing, a value has the wrong type,
or a kind is unknown. Unknown fields are ignored, so adding an optional field stays compatible
with older data.

## Supported subset

- Top-level `record`s and `variant`s; variant case payloads must be records.
- Field types: the primitives above, records, `list<T>` of a primitive or record, and `option<T>`
  directly on a field.
- Not supported: `enum`, `flags`, `tuple`, `result`, nested `option`/`list`, variants nested inside
  records, and the integer and float types not listed above.

WIT `///` and `//` comments both become doc comments in the generated code.
