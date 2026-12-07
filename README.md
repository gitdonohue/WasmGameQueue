# WasmGameQueue

## Introduction

**WasmGameQueue** is a deterministic game command queue runtime built on WebAssembly and the **WebAssembly Component Model**.

Game logic can be authored in multiple languages (Rust, C#, C/C++, Go, etc.) while avoiding traditional wire-serialization overhead (JSON/Protobuf) across the host/guest boundary via WIT and the Canonical ABI. Identical command queues execute across independent host runtimes and CPU architectures (`x86_64`, `ARM64`) and consistently yield bit-identical state transitions, responses, and cryptographic state hashes.

Front-ends are equally language-agnostic: the same game logic component and artifacts are hosted by the **.NET**, **Rust** and **C++20** runtimes and by a **browser runtime**, so one game can be played through a Rust or C++ terminal UI, a .NET terminal or desktop UI, or a web page, and a session recorded in one is replayed bit-for-bit in another. The typed game data that crosses the boundary is declared once in a WIT file, and [`tools/wit-model-gen`](tools/wit-model-gen/README.md) generates the matching codecs for the guest and every client (Rust, C#, C++ and JavaScript), packing records into a compact binary encoding.

The primary use case is **authoritative server-side validation of offline play sessions** for Games-as-a-Service (GaaS). Both **game logic** (`.wasm` components) and **static balance data** are delivered as in-band commands within the queue itself—keeping the host runtime completely game-agnostic and enabling deterministic live-ops logic and data updates mid-session. To make replaying sparse offline sessions fast, guest logic is required by the WIT interface to return the **number of ticks until the next autonomous event** (`event-schedule`), allowing replay engines to jump directly across idle tick spans without stepping single ticks.

**▶ [Web examples](https://gitdonohue.github.io/WasmGameQueue/)**

---

## Documentation Index

- **[System Architecture (`docs/architecture.md`)](docs/architecture.md)** — Full architectural specification covering topology, host/guest component blocks, next-event horizon fast-forwarding, the flat `structured-value` arena, lifecycle & GaaS live-ops protocols, offline validation security, and cross-runtime determinism rules.
- **[Host/Guest WIT Contract (`wit/game-queue.wit`)](wit/game-queue.wit)** — WebAssembly Component Model interface (`wasm-game-queue:core@0.1.0`) defining the zero-import `game-component` world, mandatory `event-schedule` returns, and Canonical ABI types.
- **[TermFarm Example Game (`examples/termfarm/`)](examples/termfarm/README.md)** — Full idle farming game based on [`indium114/termfarm`](https://github.com/indium114/termfarm): **Rust** game logic & canonical static data packs (`examples/termfarm/gamelogic/`), played through front-ends in several languages: a Rust [`ratatui`](https://ratatui.rs) CLI on the Rust runtime, a .NET [`Termina`](https://github.com/Aaronontheweb/termina) CLI and a `.NET 10` Windows App SDK (WinUI 3) desktop UI on the .NET runtime, a [web UI on the browser runtime](https://gitdonohue.github.io/WasmGameQueue/termfarm/) (`examples/termfarm/frontend/web/`), and a C++ [`termbox2`](https://github.com/termbox/termbox2) TUI on the C++20 runtime (`examples/termfarm/frontend/cpp/`), all with time-warp and one-click server replay validation.
- **[TermFarm2 Example Game (`examples/termfarm2/`)](examples/termfarm2/README.md)** — The same game with **C#** game logic and static data (NativeAOT-LLVM WebAssembly Component), played through a **Rust** [`ratatui`](https://ratatui.rs) CLI on the Rust runtime or a **.NET** Termina CLI on the .NET runtime.
- **[BosWars Web Example Game (`examples/boswars/`)](examples/boswars/README.md)** — A browser real-time strategy game in the spirit of [Bos Wars](https://codeberg.org/boswars/boswars), with **Rust** game logic (workers, gold, oil derricks, buildings, tanks, turrets, enemy waves, fog of war) and a **Rust** isometric canvas front-end on the browser runtime. It demonstrates command-queue server replay validation and live-ops balance packs in a 10 Hz RTS simulation, and is playable at [gitdonohue.github.io/WasmGameQueue/boswars/](https://gitdonohue.github.io/WasmGameQueue/boswars/). It records one `AdvanceClock` per 10 Hz tick, exports portable archives or compact command-only server uploads, stores long autosaves in IndexedDB, and includes a separate-process headless validator plus deterministic bot/soak matrix and browser-vs-native replay check. This example is **GPL-2.0-only**, compatible with Bos Wars; it is independent, contains no Bos Wars assets, and carries the [Bos Wars attribution and licensing notice](examples/boswars/NOTICE.md).

---

## System Architecture

Every play session is modeled as a discrete-event deterministic Replicated State Machine $(\Sigma_{k+1}, R_k) = \Delta(\Sigma_k, C_k)$ where active logic, hydrated static data namespaces, guest simulation state, current simulation tick, scheduled next-event horizon, and a rolling `SHA-256` transcript hash advance purely from queue inputs.

### Component Blocks

Each host runtime implementation is composed of six core subsystems paired with a zero-import Guest WASM Component:

1. **Queue Frame Decoder & Value Validator** — Validates monotonic sequence numbers, logical ticks, and acyclic forward-indexed `structured-value` DAG invariants (`child_index > parent_index`, canonically sorted map keys).
2. **Queue Sequencer & Horizon Scheduler** — Deterministic lifecycle state machine (`Unbound` $\rightarrow$ `Bootstrap` $\rightarrow$ `Active` / `Faulted`) that tracks `next_event_tick`, fast-forwards due autonomous events via `step-next-event` without single-tick stepping, routes host control commands (`InitSession`, `LoadLogic`, `UpgradeLogic`, `LoadStaticData`, `AdvanceClock`, `CreateSnapshot`, `RestoreSnapshot`), and dispatches `DomainCommand` items.
3. **Artifact Resolver & Catalog Verifier** — Resolves content-addressed (`SHA-256`) logic components and static data packs from a trusted GaaS artifact catalog (on validation servers) or verified inline replay bundles.
4. **WASM Component Sandbox** — Validates guest modules against the deterministic WASM subset (rejecting WASI imports, `threads`, and `relaxed-simd`), enforces deterministic `ExecutionProfile` limits (64 KiB page caps, NaN canonicalization, cascade/event-span bounds, canonical opcode fuel), and performs Canonical ABI lifting/lowering.
5. **Snapshot & Lineage Manager** — Orchestrates `export-state`, `import-state`, and `migrate-state` calls, binding guest state and pending `event-schedule` horizons together with the exact active `logic_digest` and ordered `static_data_manifest`.
6. **Transcript Hasher & Response Emitter** — Emits `1:1` correlated `ResponseEnvelope` receipts (bundling any intermediate scheduled tick events alongside the command outcome) and maintains the rolling `SHA-256` session commitment.

### Protocols

- **Next-Event Fast-Forward Protocol** — Every state-transitioning guest function returns a mandatory `event-schedule` (`after-ticks(u64)` or `none-scheduled`). Hosts jump directly from scheduled event tick to scheduled event tick (`ev_tick <= cmd.tick` resolved prior to `cmd`), reducing hours of sparse offline replay to $O(\text{events} + \text{commands})$ boundary calls and guaranteeing identical call traces between 60 Hz live clients and fast-replay validation servers.
- **Host $\leftrightarrow$ Guest Component Protocol (`wit/game-queue.wit`)** — Pure export-driven WIT world (`game-component` with zero host imports) exchanging typed envelopes and flat `structured-value` node arenas directly across the Canonical ABI.
- **Live-Ops GaaS Update Protocol** — Supports in-band static balance hot-swaps (`replace-all` and `overlay` modes per namespace) and atomic `UpgradeLogic` handoffs (`old.export-state` $\rightarrow$ instantiate new component $\rightarrow$ replay active static data manifest $\rightarrow$ `new.migrate-state`), dynamically recalculating `event-schedule` horizons across updates.
- **Offline Recording & Server Validation Protocol** — Clients start from a server-signed **Session Anchor**, execute and log commands offline against content digests, and upload compact command streams on reconnect. Validation servers enforce artifact allowlists and clock envelopes, fast-forward replay from the trusted anchor, and verify final state and transcript hashes.
- **HMAC Signing for Server-Side Authority** — Validation servers sign session anchors, validation receipts and artifact catalogs with rotating HMAC-SHA256 keys (`WGQH` records). `ValidationAuthority` (Rust and .NET) checks an uploaded segment against its anchor (signature, sequence, clock envelope, actor), replays it from a server checkpoint, and returns a signed receipt linked to the next anchor. See [§5.6](docs/architecture.md#56-hmac-signing-for-server-side-authority).
- **Cross-Runtime Determinism Protocol** — Mandates positive quiet NaN canonicalization (`0x7fc00000` / `0x7ff8000000000000`), guest-compiled math (`libm`/fixed-point), identical `memory.grow` ceilings, canonical trap codes, and domain-separated little-endian `SHA-256` hashing.

See **[`docs/architecture.md`](docs/architecture.md)** for full state diagrams, sequence flows, and determinism rules.

---

## Data Specifications

- **Input Command Queue (`WGQI`)** — Append-only stream of versioned `CommandEnvelope` frames carrying monotonic sequence numbers, logical clock ticks, lifecycle/artifact/clock-advance commands, and `structured-value` domain payloads (with optional content-addressed inline artifact bundling for standalone replays).
- **Output Response Queue (`WGQO`)** — `1:1` sequence-correlated stream of `ResponseEnvelope` records capturing fast-forwarded `scheduled_steps`, `Applied` outcomes (structured return values + ordered `domain-event` intents), `DomainRejected` rule errors, or canonical fault codes alongside `next_event_tick` and rolling `SHA-256` transcript digests.
- **State Snapshots (`WGQS`)** — Self-describing checkpoint envelopes binding session lineage (`sequence`, `logical_tick`, `next_event_tick`, `transcript_digest`), active `logic_digest`, ordered `static_data_manifest`, and the guest `state-snapshot`.

---

## Runtimes

`WasmGameQueue` targets four **independent native host runtimes** verified against a shared cross-runtime, cross-architecture (`x86_64` / `ARM64`) Golden Conformance Suite:

- **[Browser Runtime (`runtimes/web/`)](runtimes/web/README.md)** - The Rust runtime compiled to `wasm32-unknown-unknown` without Wasmtime, plus a sandbox that runs zero-import, single-module game logic components on the browser's WebAssembly engine through a host-side Canonical ABI. It powers the [TermFarm web front-end](examples/termfarm/frontend/web/README.md) ([play online](https://gitdonohue.github.io/WasmGameQueue/termfarm/)) and the [BosWars Web front-end](examples/boswars/README.md) ([play online](https://gitdonohue.github.io/WasmGameQueue/boswars/)). Fuel and NaN canonicalization are not available in browsers.
- **[.NET Runtime (`runtimes/dotnet/`)](runtimes/dotnet/WasmGameQueue.slnx)** — Native C# / `.NET 10.0` implementation (`WasmGameQueue.Protocol` + `WasmGameQueue.Runtime`) wired to `Wasmtime` Component Model (`WithComponentModel`, `WithCraneliftNaNCanonicalization`, zero-import `ComponentLinker`, deterministic memory/fuel limits, `WGQI`/`WGQO`/`WGQS` binary codecs, and Next-Event `QueueSequencer`). Build and test with `dotnet test runtimes/dotnet/WasmGameQueue.slnx`.
- **[Rust Runtime (`runtimes/rust/`)](runtimes/rust/Cargo.toml)** — Native Rust implementation (`wasm-game-queue-protocol` + `wasm-game-queue-runtime`) on `wasmtime` with the same wire codecs, Next-Event `QueueSequencer`, artifact catalog loader and deterministic sandbox as the .NET runtime, targeting high-density Linux validation services, CLI replay/bisect tooling, and Rust game engines. Build and test with `cargo test` in `runtimes/rust`.
- **[C++ Runtime (`runtimes/cpp/`)](runtimes/cpp/README.md)** — C++20 port of the Rust runtime (`wgq::runtime`): the same `WGQI`/`WGQO`/`WGQS` codecs, Next-Event `QueueSequencer`, artifact catalog loader and canonical hashing, with the game logic hosted on the Wasmtime C API's Component Model support (plus an independent host-side Canonical ABI sandbox for cross-checking).
