# WasmGameQueue System Architecture

## 1. Architectural Overview & Core Principles

**WasmGameQueue** is a deterministic, game-agnostic command queue runtime built on the **WebAssembly Component Model**. It executes ordered streams of commands—including the loading and live updating of game logic and static balance data—so that identical command queues executed on independent host runtimes (**.NET**, **Rust**, **C**) and across CPU architectures (`x86_64`, `ARM64`) yield bit-identical state transitions, responses, and cryptographic state commitments.

### Formal Execution Model

The runtime models every play session as a discrete-event deterministic Replicated State Machine (RSM):

$$(\Sigma_{k+1}, R_k) = \Delta(\Sigma_k, C_k)$$

At sequence step $k$, the composite runtime state $\Sigma_k = \langle L_k, D_k, S_k, \tau_k, \eta_k, H_k \rangle$ consists of:

- **$L_k$ (Active Logic Component)**: Content-addressed WebAssembly Component (`SHA-256` digest) implementing `wasm-game-queue:core/game-component`.
- **$D_k$ (Active Static Data Catalog)**: Ordered map of `namespace -> static-data-pack` (`SHA-256` digests) currently hydrated in guest memory.
- **$S_k$ (Guest Simulation State)**: Encapsulated linear memory state of $L_k$, exportable as a canonical `state-snapshot`.
- **$\tau_k$ (Simulation Clock Tick)**: Current monotonic logical tick (`u64`).
- **$\eta_k$ (Next-Event Horizon)**: Optional target tick (`u64` or $\infty$ when quiescent) computed from the mandatory `event-schedule` returned by guest logic, enabling $O(\text{events})$ fast-forward replay across arbitrarily sparse command streams.
- **$H_k$ (Rolling Transcript Hash)**: Cryptographic hash chain committing to every processed command $C_0 \dots C_k$ and emitted response $R_0 \dots R_k$ (including autonomous tick events).

### Guiding Architectural Principles

1. **Logic and Static Data as Commands**: Host runtimes contain zero game-specific schemas or rules. Loading initial game logic (`LoadLogic`), hydrating or hot-patching static tables (`LoadStaticData`), upgrading game versions mid-session (`UpgradeLogic`), advancing idle clocks (`AdvanceClock`), and checkpointing (`CreateSnapshot` / `RestoreSnapshot`) are first-class commands inside the input queue.
2. **Next-Event Horizon Fast-Forwarding**: Every state-transitioning guest function is required by the WIT type signature to return `event-schedule` (`none-scheduled` or `after-ticks(delta)`). Rather than stepping empty ticks one by one, both live clients and server replay engines jump directly from scheduled event tick to scheduled event tick, replaying hours of sparse offline play in milliseconds while producing identical WASM call traces.
3. **Zero-Ambient-Authority Sandbox**: Guest WASM components export the `guest-logic` WIT interface and import **nothing** (`0` host imports). `wasi:clocks`, `wasi:random`, `wasi:filesystem`, `wasi:sockets`, and environment variables are strictly prohibited. Logical time, PRNG seeds, static data, and player actions enter exclusively through the command stream.
4. **Low-Overhead Structured Boundary**: Rather than serializing/deserializing JSON or Protobuf across raw WASM pointers, host and guest exchange typed WIT records and a flat, cache-contiguous **Structured Value Arena** (`structured-value`) lifted and lowered directly via the WebAssembly **Canonical ABI**.
5. **Clean-Room Multi-Runtime Independence**: `.NET`, `Rust`, and `C` runtimes are independent native implementations bound by this architecture specification, the WIT contract (`wit/game-queue.wit`), canonical hashing rules, and a shared cross-runtime conformance test suite.

---

## 2. System Context & End-to-End Topology

The primary production topology is **client-side offline execution with authoritative server-side replay validation** for Games-as-a-Service (GaaS).

```
┌──────────────────────────────────────────────────────────────────────────────┐
│                              CLIENT DEVICE                                   │
│  ┌──────────────┐   Commands    ┌─────────────────────────────────────────┐  │
│  │ Game UI /    │──────────────▶│ Local WasmGameQueue Runtime (.NET / C)  │  │
│  │ Engine Loop  │◀──────────────│  • Sequencer   • WASM Component Host    │  │
│  └──────────────┘   Responses   │  • Local CAS   • Snapshot Manager       │  │
│                                 └───────────┬──────────────────┬──────────┘  │
│                                             │ Append           │ Persist     │
│                                             ▼                  ▼             │
│                                  [Input Command Log]   [Local Checkpoints]   │
└─────────────────────────────────────────────┼───────────────────────────────┘
                                              │
                     Reconnect / Sync Upload  │  (Anchor ID + Command Stream
                                              │   + Claimed Final Hashes)
                                              ▼
┌──────────────────────────────────────────────────────────────────────────────┐
│                           VALIDATION BACKEND                                 │
│  ┌──────────────────────┐       ┌─────────────────────────────────────────┐  │
│  │ Session Sync Gateway │──────▶│ Server WasmGameQueue Runtime (Rust/.NET)│  │
│  └──────────────────────┘       │  • Enforces Catalog Allowlist           │  │
│                                 │  • Replays Queue from Trusted Anchor    │  │
│  ┌──────────────────────┐       │  • Compares Transcript & State Hashes   │  │
│  │ Trusted GaaS Catalog │──────▶└───────────┬──────────────────┬──────────┘  │
│  │ (.wasm & Static CAS) │                   │ Valid            │ Divergent   │
│  └──────────────────────┘                   ▼                  ▼             │
│                                  [Commit New Anchor    [Reject / Bisect      │
│                                   & Side Effects]       Tampered Sequence]   │
└──────────────────────────────────────────────────────────────────────────────┘
```

---

## 3. Component Blocks

### 3.1 Host Runtime Internal Blocks

Every native runtime implementation (`.NET`, `Rust`, `C`) is structured into six modular subsystems with strict separation of concerns:

```
                   Input Command Queue
                           │
                           ▼
             ┌───────────────────────────┐
             │  1. Queue Frame Decoder   │  Sequence continuity, protocol framing,
             │     & Value Validator     │  DAG topological bounds check
             └─────────────┬─────────────┘
                           │ Validated CommandEnvelope
                           ▼
             ┌───────────────────────────┐        ┌───────────────────────────┐
             │    2. Queue Sequencer     │◀──────▶│  3. Artifact Resolver &   │
             │   (Lifecycle Coordinator) │        │     Catalog Verifier      │
             └──────┬─────────────┬──────┘        │  (SHA-256 CAS + Allowlist)│
                    │             │               └───────────────────────────┘
     Control/Snap   │             │ Domain / Lifecycle Calls
                    ▼             ▼
      ┌──────────────────┐   ┌────────────────────────────────────────────────┐
      │ 5. Snapshot &    │   │          4. WASM Component Sandbox             │
      │    Lineage Mgr   │◀─▶│  • Deterministic Validator (no WASI/threads)   │
      └────────┬─────────┘   │  • Execution Profile (NaN canon, memory cap)   │
               │             │  • Canonical ABI Lifter / Lowerer              │
               │             │  ┌──────────────────────────────────────────┐  │
               │             │  │ Guest Component (wasm-game-queue:core)   │  │
               │             │  └──────────────────────────────────────────┘  │
               │             └───────────────────────┬────────────────────────┘
               └──────────────────┬──────────────────┘
                                  ▼
                    ┌───────────────────────────┐
                    │  6. Transcript Hasher &   │  Rolling SHA-256 commitment,
                    │     Response Emitter      │  1:1 correlated receipts
                    └─────────────┬─────────────┘
                                  │
                                  ▼
                        Output Response Queue
```

| Block | Responsibilities |
| :--- | :--- |
| **1. Queue Frame Decoder & Value Validator** | Reads raw queue frames, enforces strictly consecutive `sequence` numbers and non-decreasing `logical_clock.tick`, validates UTF-8 strings, and verifies that every `structured-value` node arena is a valid forward-indexed DAG (`child_index > parent_index`, unique sorted map keys). |
| **2. Queue Sequencer** | Central deterministic state machine and **Next-Event Horizon Scheduler**. Tracks `sim_tick` and `next_event_tick`, fast-forwards due autonomous events via `step-next-event` prior to any command at `cmd.tick`, executes host control commands (`InitSession`, `LoadLogic`, `UpgradeLogic`, `LoadStaticData`, `RemoveStaticData`, `AdvanceClock`, `CreateSnapshot`, `RestoreSnapshot`, `AssertStateHash`), and dispatches `DomainCommand` items. |
| **3. Artifact Resolver & Catalog Verifier** | Resolves `sha256-digest` references for `.wasm` logic components and static data packs. Supports **Registry/CAS Mode** (production validation servers resolving pre-registered, signed GaaS artifacts) and **Inline Bundle Mode** (self-contained replay archives where inline bytes are verified against `SHA-256` before loading). |
| **4. WASM Component Sandbox** | Validates the guest binary against the Deterministic WASM Profile, enforces memory/table/fuel ceilings, canonicalizes floating-point NaNs, and executes Canonical ABI lifting/lowering into `guest-logic` exports. |
| **5. Snapshot & Lineage Manager** | Coordinates `export-state` / `import-state` / `migrate-state` calls. Wraps guest snapshots in an authoritative host envelope containing the exact `sequence`, active `logic_digest`, ordered `static_data_manifest`, and `transcript_hash` needed to resume deterministically. |
| **6. Transcript Hasher & Response Emitter** | Produces one deterministic `ResponseEnvelope` per input command and updates the rolling `SHA-256` transcript hash $H_k = \text{SHA256}(H_{k-1} \parallel \text{Canon}(C_k) \parallel \text{Canon}(R_k))$. |

### 3.2 Guest WASM Component Internal Blocks

Game developers author logic in any language with Component Model support (Rust, C#, C/C++, Go/TinyGo, MoonBit) targeting [`wit/game-queue.wit`](../wit/game-queue.wit):

1. **WIT Binding Layer (`wit-bindgen` / `componentize-dotnet`)**: Auto-generated Canonical ABI glue converting lifted buffers into idiomatic guest types.
2. **Static Data Index**: In-memory read-only lookup structures hydrated when `apply-static-data` is called. Subsequent game commands query these native structures in WASM linear memory with zero host boundary crossings.
3. **Command Dispatcher & Precondition Guard**: Validates command rules against static data and current state *before* mutating state (or via transactional staging) so `err(domain-rejection)` leaves simulation state and scheduled event horizons untouched.
4. **Simulation Core, Event Horizon Queue & Explicit PRNG**: Pure deterministic state structs stepped using an explicit PRNG (e.g., `PCG64` or `Xoshiro256**`) seeded by `session-init.initial-seed`, paired with an internal deterministic priority queue (min-heap) of scheduled autonomous timers so the guest can always report the exact `after-ticks(delta)` until the next state-changing event.
5. **Snapshot & Schema Migration Engine**: Implements `export-state`, `import-state`, and `migrate-state` to preserve simulation state and pending event horizons across checkpoints and GaaS logic updates.

> **Multi-Language Guest Composition**: Complex games can internally compose multiple WASM Components (for example, a combat solver in Rust and an economy engine in C#) linked together via strongly-typed, game-specific WIT interfaces using `wasm-tools compose` / `wac`. The composed artifact still exposes the single standard `world game-component` outward to `WasmGameQueue`.

---

## 4. Component Model Boundary & Structured Value Architecture

### 4.1 Solving the Generic-Host vs. Zero-Serialization Tension

A core architectural challenge arises from combining two requirements:
1. The host runtime cannot have game-specific command types baked in.
2. Passing commands across the WASM boundary should leverage the WebAssembly Component Model to avoid costly wire-format parsing (JSON/Protobuf) on every command.

`WasmGameQueue` resolves this with a **Two-Plane Envelope + Flat Structured Value Arena** design defined in [`wit/game-queue.wit`](../wit/game-queue.wit):

- **Control Plane (Host-Interpreted)**: Lifecycle, artifact loading, and snapshot commands are typed directly at the host queue layer.
- **Domain Plane (Guest-Interpreted via Canonical ABI)**: Domain command arguments, static data payloads, responses, events, and structured state pass across WIT using `structured-value`—a flat, non-recursive node arena (`list<value-node>`).

### 4.2 Flat `structured-value` Arena

Because WIT types form a strict DAG (direct recursive types like `variant val { list(list<val>) }` are illegal in WIT), and deeply nested pointer trees cause excessive `cabi_realloc` calls, `structured-value` represents arbitrary structured trees as a contiguous array of `value-node` elements with the root at `nodes[0]`:

```
Example Command: { skill_id: "fireball", target_pos: [120, 45] }

nodes[0]: mapping([ { key: "skill_id", node_index: 1 },
                    { key: "target_pos", node_index: 2 } ])
nodes[1]: scalar(str-val("fireball"))
nodes[2]: sequence([ 3, 4 ])
nodes[3]: scalar(s32-val(120))
nodes[4]: scalar(s32-val(45))
```

**Canonical Invariants (enforced by Host Decoder before Guest dispatch):**
- **Forward Topological Order**: A node at index $i$ may only reference child indices $j > i$ and $j < \text{len}(\text{nodes})$. Cycles and out-of-bounds indices are structurally impossible.
- **Tree Reachability (No Unreferenced Garbage / Aliasing)**: Every index $1 \dots N-1$ is referenced exactly once from an ancestor starting at `0`, guaranteeing a unique canonical layout for hashing.
- **Canonical Map Ordering**: `mapping` entries are sorted strictly in ascending lexicographic order of UTF-8 `key` bytes with no duplicate keys.
- **Zero Idle-Tick Crossing**: Because guest functions return `event-schedule` (`none-scheduled` or `after-ticks(u64)`), the host never steps across idle simulation ticks. Boundary crossings scale strictly as $O(\text{commands} + \text{scheduled events})$ rather than $O(\text{elapsed ticks})$.

---

## 5. Protocols

### 5.1 Queue Execution & Lifecycle State Machine

Each queue runner instance follows a strict deterministic lifecycle:

```
                  InitSession                 LoadLogic
  ┌───────────┐ ──────────────▶ ┌───────────┐ ──────────▶ ┌────────┐
  │  Unbound  │                 │Bootstrap  │             │ Active │◀──────────┐
  └─────┬─────┘                 └───────────┘             └───┬────┘           │
        │                                                     │                │
        │ RestoreSnapshot                                     │ DomainCommand  │
        │ (loads logic + static                               │ AdvanceClock   │
        │  packs + guest state                                │ LoadStaticData │
        │  + event-schedule)                                  │ CreateSnapshot │
        └────────────────────────────────────────────────────▶│ UpgradeLogic   │
                                                              └───────┬────────┘
                                                                      │
                                                   Fatal Error / Trap │
                                                                      ▼
                                                               ┌─────────────┐
                                                               │   Faulted   │
                                                               └─────────────┘
```

#### Host Command Categories

Before executing **any** command in the `Active` state stamped with `cmd.tick`, the Host Sequencer first runs the **Next-Event Fast-Forward Loop** (§5.2) to process all autonomous guest events scheduled at `<= cmd.tick` and advances `sim_tick` to `cmd.tick`.

| Command Kind | Valid States | Execution Semantics |
| :--- | :--- | :--- |
| `InitSession` | `Unbound` | Establishes `session_id`, `ExecutionProfile`, `initial_seed`, and genesis `logical_clock` (`seq = 0`). Transitions to `Bootstrap`. |
| `LoadLogic` | `Bootstrap` | Resolves `.wasm` component by `sha256-digest`, validates deterministic WASM profile, instantiates component, calls `describe()` and `init-session(...)`, and records initial `next_event_tick`. Transitions to `Active`. |
| `LoadStaticData` | `Active` | Fast-forwards due events `<= tick`, resolves static data pack by `sha256-digest`, updates host `StaticDataManifest` (`replace-all` or `overlay`), calls `guest-logic.apply-static-data(clock, pack)`, and updates `next_event_tick`. |
| `RemoveStaticData` | `Active` | Fast-forwards due events `<= tick`, removes `namespace` from host static data manifest, calls `guest-logic.remove-static-data(clock, namespace)`, and updates `next_event_tick`. |
| `DomainCommand` | `Active` | Fast-forwards due events `<= cmd.clock.tick`, invokes `guest-logic.apply-command(cmd)`, updates `next_event_tick` on `ok`, and emits `CommandReceipt` or `DomainRejection`. |
| `AdvanceClock` | `Active` | Fast-forwards all scheduled autonomous events `<= target_tick` and advances `sim_tick = target_tick` without invoking a player action (used when syncing/closing an idle offline session). |
| `UpgradeLogic` | `Active` | Fast-forwards due events `<= tick`, then performs atomic live-ops state handoff from $L_{\text{old}}$ to $L_{\text{new}}$ and adopts $L_{\text{new}}$'s migrated `event-schedule` (see §5.4). |
| `CreateSnapshot` | `Active` | Fast-forwards due events `<= tick`, invokes `guest-logic.export-state(tick)` (capturing remaining `after-ticks` relative to `tick`), packages lineage metadata + state digest, and emits snapshot receipt. |
| `RestoreSnapshot` | `Unbound` | Verifies snapshot digest, resolves pinned `logic_digest` and ordered `static_data_manifest`, instantiates component, replays static data bindings, calls `import-state(snapshot)`, and restores `sim_tick` and `next_event_tick`. Transitions to `Active` at `seq = snapshot.seq`. |
| `AssertStateHash` | `Active` | Fast-forwards due events `<= tick`, calls `guest-logic.compute-state-hash()`, and compares against expected `sha256-digest`. |

#### Three-Tier Error Isolation Protocol

To ensure `.NET`, `Rust`, and `C` runtimes handle failures identically:

1. **Domain Rejection (`result::err(domain-rejection)`)**: A player attempted an invalid game move (e.g., `"INSUFFICIENT_STAMINA"`). Note that any autonomous events scheduled at `<= cmd.clock.tick` have *already* legitimately fired prior to `apply-command`; `apply-command` itself MUST leave post-event guest state and `next_event_tick` unmodified. The runtime records any pre-command scheduled events alongside the `DomainRejected` result in the Output Queue, advances `sequence` and `transcript_hash`, and stays `Active`.
2. **Lifecycle Failure (`result::err(lifecycle-failure)`)**: Returned by `init-session`, `apply-static-data`, `step-next-event`, `export-state`, `import-state`, or `migrate-state` (or synthesized by the host on schedule overflow / cascade limit exhaustion). During `UpgradeLogic` or `LoadStaticData` with `atomic-rollback`, the runtime discards the candidate instance/pack; otherwise transitions to `Faulted` with a deterministic `LifecycleFault` response.
3. **Sandbox Trap (WASM Engine Fault)**: Triggered by WASM `unreachable`, integer divide-by-zero, out-of-bounds memory access, call-stack exhaustion, or deterministic instruction fuel exhaustion. Because guest linear memory may be partially mutated, the instance is immediately poisoned. The runtime maps the fault to a **Canonical Trap Code** (`Unreachable`, `MemoryOutOfBounds`, `TableOutOfBounds`, `StackOverflow`, `IntegerOverflow`, `IntegerDivideByZero`, `OutOfFuel`), emits a `TrapFault` response (never hashing host-specific stack traces or OS strings), and transitions to `Faulted` (or rolls back to the last in-memory snapshot if configured in session policy).

---

### 5.2 Next-Event Fast-Forward & Sparse Replay Protocol

Offline and asynchronous games frequently exhibit **sparse command streams**—for example, a player issues two commands separated by hours of logical ticks (`ticks = 100` and `ticks = 432,100`). Calling a single-tick `step()` function 432,000 times during server validation would waste orders of magnitude more CPU than executing the commands themselves.

To eliminate single-tick replay, `wit/game-queue.wit` enforces a **Mandatory Event-Horizon Contract** at the type level: every state-initializing, state-mutating, or state-restoring export MUST return `event-schedule`:

- `event-schedule::none-scheduled` ($\eta = \infty$): Simulation is quiescent; zero autonomous state changes can occur regardless of how many ticks elapse before the next command.
- `event-schedule::after-ticks(delta)` ($\eta = \tau + \text{delta}$): The next autonomous internal event (e.g., crafting timer completion, buff expiry, wave spawn) fires in exactly `delta` ticks.

```
Sparse Replay Timeline (432,000 elapsed ticks, 3 total WASM boundary calls):

  tick=100                 tick=350                tick=1,100                          tick=432,100
     │                        │                        │                                    │
     ▼ apply-command(C₁)      ▼ step-next-event(350)   ▼ step-next-event(1100)              ▼ apply-command(C₂)
  [Host] ──skip 250 ticks──▶ [Host] ──skip 750 ticks─▶ [Host] ────skip 431,000 ticks─────▶ [Host]
     │                        │                        │                                    │
     └─ returns               └─ emits "buff.expired"  └─ emits "craft.done"                └─ returns outcome
        after-ticks(250)         after-ticks(750)         none-scheduled (quiescent!)          + new schedule
```

#### Deterministic Fast-Forward Algorithm

When advancing the session toward an incoming queue command at `target_tick` (`target_tick >= sim_tick`):

1. Maintain `zero_tick_chain = 0` and `stepped_events = 0`.
2. **While** `next_event_tick` is `Some(ev_tick)` **and** `ev_tick <= target_tick`:
   - Enforce `stepped_events < ExecutionProfile.max_events_per_advance` (else fault with `EventSpanLimitExceeded`).
   - Set `sim_tick = ev_tick` and invoke `guest.step-next-event(ev_tick)` $\rightarrow$ `tick-outcome { events, schedule }`.
   - Record `(ev_tick, events)` into the current command's `scheduled_steps` receipt log.
   - Compute updated `next_event_tick` from `schedule`:
     - `none-scheduled` $\rightarrow$ `next_event_tick = None`, `zero_tick_chain = 0`.
     - `after-ticks(0)` $\rightarrow$ increment `zero_tick_chain`; enforce `zero_tick_chain <= ExecutionProfile.max_zero_tick_cascades` (else fault with `ZeroTickCascadeLimitExceeded`); `next_event_tick = Some(sim_tick)`.
     - `after-ticks(delta)` (`delta > 0`) $\rightarrow$ checked `u64` addition `sim_tick + delta` (overflow faults with `ScheduleTickOverflow`); `next_event_tick = Some(sim_tick + delta)`, `zero_tick_chain = 0`.
   - Increment `stepped_events`.
3. Set `sim_tick = target_tick` and execute the incoming command at `target_tick`.

#### Protocol Invariants

- **Same-Tick Tie-Breaking (`ev_tick <= cmd.tick`)**: Autonomous events scheduled at tick $T$ ALWAYS execute *before* external commands stamped with tick $T$. If a skill cooldown expires at tick `350`, a player command casting that skill at tick `350` observes the cooldown as expired.
- **Live vs. Replay Call-Trace Equivalence**: Host runtimes (including 60 Hz real-time client loops) MUST NEVER call `step-next-event` at unscheduled intermediate ticks (`tick < next_event_tick`). On idle client frames where `render_tick < next_event_tick` and no player input occurred, the client makes zero WASM calls—guaranteeing that live client execution and server fast-forward replay produce the **exact same sequence of WASM invocations**.
- **Snapshot Transparency**: `CreateSnapshot` at `tick = T` fast-forwards due events `<= T` and exports `after-ticks(next_event_tick - T)` without mutating guest simulation state or triggering an unscheduled step at `T`. Restoring from that snapshot and replaying onward fires `step-next-event(next_event_tick)` at the identical tick as an uninterrupted run.
- **Lazy Curves Over Polling Timers**: Guest logic SHOULD represent continuous rates (e.g., mana/stamina regeneration, resource trickle) algebraically as `(anchor_value, anchor_tick, rate)` evaluated lazily when read, scheduling `after-ticks(delta)` *only* when hitting a cap or threshold triggers a discrete rule transition.

---

### 5.3 Host ↔ Guest Invocation & Memory Protocol

All interactions across `world game-component` obey the WebAssembly Component Model Canonical ABI:

1. **Pure Export Call Model**: Every boundary crossing is initiated by the Host calling an exported `guest-logic` function. Guest components never call back into Host imports during execution, eliminating re-entrancy hazards.
2. **Deterministic Allocation**: When lowering `structured-value` or `static-data-pack` arguments into Guest memory, the Host invokes the Guest's exported `cabi_realloc` in exact Canonical ABI traversal order, producing identical heap layouts across `.NET`, `Rust`, and `C` hosts.
3. **Post-Return Cleanup**: After lifting a `command-outcome`, `tick-outcome`, or `state-snapshot` out of Guest memory, the Host invokes the Canonical ABI `cabi_post_<func>` export so the Guest deterministically frees temporary return buffers before the next call runs.

---

### 5.4 Live-Ops Update Protocol (Games-as-a-Service)

In live-service games, static balance data and game logic frequently update while long-lived offline or asynchronous sessions are in progress. Both updates occur deterministically **in-band** within the command queue after advancing due events up to the update command's `tick`.

#### Static Data Hot-Swap (`LoadStaticData`)
1. Host maintains an ordered `StaticDataManifest` recording the sequence of active packs per `namespace` (for `replace-all`, the latest pack replaces the namespace history; for `overlay`, the pack appends to the namespace's overlay chain).
2. Host resolves `content-digest` via `ArtifactResolver`, verifies `SHA-256`, calls `guest.apply-static-data(clock, pack)`, and updates `next_event_tick` from the returned `event-schedule` (allowing live balance patches to adjust active timer durations deterministically).
3. Keeping the compacted `StaticDataManifest` in snapshot headers guarantees that when `RestoreSnapshot` or `UpgradeLogic` instantiates a fresh WASM component, replaying `apply-static-data` in canonical `(namespace ASC, overlay_order ASC)` order reconstructs the exact static data state.

#### Stateful Game Logic Upgrade (`UpgradeLogic`)

```
Host Sequencer                 Old Logic (v1.2)               New Logic (v1.3)
      │                               │                              │
      ├── 0. Fast-forward due events (ev_tick <= cmd.tick) ─────────▶│ (on v1.2)
      ├── 1. export-state(cmd.tick) ─▶│                              │
      │◀──── state-snapshot (v1.2) ───┤                              │
      │                               │                              │
      ├── 2. Instantiate & describe() ──────────────────────────────▶│
      ├── 3. Replay active StaticDataManifest (apply-static-data) ──▶│
      ├── 4. migrate-state(clock, v1.2, snapshot, params) ──────────▶│
      │◀──── ok(new_event_schedule) ─────────────────────────────────┤
      ├── 5. compute-state-hash() ──────────────────────────────────▶│
      │◀──── new_state_digest ───────────────────────────────────────┤
      │                               │                              │
      ├── 6. Dispose Old Sandbox ────▶╳                   (Active Instance)
```

- **Atomicity**: Because `Old Logic (v1.2)` and `New Logic (v1.3)` occupy completely separate WASM linear memories, if steps 2–4 fail or trap in `New Logic`, `New Logic` is discarded and `Old Logic` (already cleanly stepped to `cmd.tick`) remains completely uncorrupted.

---

### 5.5 Offline Play & Server-Side Validation Protocol

1. **Session Anchor Establishment**:
   - Before going offline, the client obtains an HMAC-signed **Session Anchor** (§5.6). It carries the session id, the next expected sequence, the anchor tick, the state and transcript digests, the server checkpoint to resume from, the authenticated principal and an expiry.
   - For genesis sessions (`anchor_seq = 0`), the client starts with `InitSession` + `LoadLogic` + `LoadStaticData`.
2. **Offline Client Execution**:
   - Player actions append `DomainCommand` envelopes stamped with monotonically advancing client `logical_clock.tick` values.
   - Local runtime executes commands immediately for zero-latency responsiveness and periodically records local `CreateSnapshot` recovery checkpoints so app restarts do not replay from `seq = 0`.
   - Commands reference logic and static data by **32-byte `SHA-256` digest** rather than embedding multi-megabyte `.wasm` binaries in the upload stream.
3. **Server-Side Validation & Security Enforcement**:
   - Upon reconnection, the client uploads a `WGQU` segment: the signed anchor, `commands[next_sequence .. N]`, `claimed_state_hash` and `claimed_transcript_hash` (§5.6). The server answers with a signed **Validation Receipt**. When the segment is accepted, the server also returns the signed anchor for the next segment.
   - Before executing the stream, the server's **Policy Validator** verifies:
     - **Trusted Artifact Allowlist**: Every `LoadLogic`, `UpgradeLogic`, and `LoadStaticData` digest MUST exist in the server's signed GaaS Artifact Catalog and satisfy version sunset/deprecation windows. Untrusted client-supplied `.wasm` code is never executed.
     - **Logical Clock Envelope**: `tick` deltas must fall within plausible bounds `[anchor_wall_time, server_receive_time + skew_tolerance]` to prevent offline speed-hacking / time-travel exploits.
     - **Actor Authorization**: `domain-command.actor-id` matches the authenticated session principal.
   - Server loads the authoritative `anchor_snapshot` from server storage, replays `commands[anchor_seq+1 .. N]`, and verifies `server_state_hash == claimed_state_hash` and `server_transcript_hash == claimed_transcript_hash`.
4. **Entropy & Secret-Outcome Anti-Cheat (Loot Lookahead Mitigation)**:
   - Deterministic client PRNG prevents forged stats, currency edits, cooldown bypasses, and invalid physics/combat moves, *provided* the player cannot profitably reset local storage to preview secret outcomes (save-scumming).
   - High-value secret outcomes (e.g., gacha pulls, mystery chests) emit a deterministic `domain-event` intent (`"loot.roll-requested"`, locking/deducting the key in simulation state) during offline play; the server resolves the secret reward upon validation using server-only entropy and injects the granted reward command at the start of the next anchored segment.

---

### 5.6 HMAC Signing for Server-Side Authority

Validation servers sign what they hand out with **HMAC-SHA256**, so a client (or a compromised edge service) cannot invent an anchor, claim a verdict the server never gave, or point a server at an unpublished catalog. The keys stay on the server side: clients store and return signed records but cannot read their keys or verify them. That is the point of a symmetric MAC: only a holder of the key can create a valid record. Implemented in both runtimes: the protocol types are `signing.rs` / `Signing.cs`, and the server logic is `ValidationAuthority` in `authority.rs` / `Authority/ValidationAuthority.cs`.

**Signed record (`WGQH`).** Every signed record has the same envelope (little-endian, strings and bytes prefixed by their `u32` length):

```text
"WGQH" | spec_version: u16 | kind: u8 | key_id: string | body: bytes | mac: [u8; 32]
mac = HMAC-SHA256(secret[key_id], "WGQ-SIG\x01" || every byte before mac)
```

- The `kind` is part of the MAC, so a signature cannot be moved to another kind of record: `1` session anchor, `2` validation receipt, `3` catalog signature.
- **Key rotation.** `key_id` (1 to 64 bytes) selects the key in an `HmacKeyRing`. The ring signs with its active key and verifies with every key it still holds: `rotate_to` / `RotateTo` switches the signing key, and `retire` / `Retire` drops an old one. Secrets must be at least 32 bytes, and MACs are compared in constant time.
- **Record digests.** `signed_record_digest` (SHA-256 of the whole record, MAC included) names a record. Receipts use it to link to anchors.
- Bodies use the canonical encodings of §6.4. `runtimes/rust/crates/protocol/tests/vectors/signed_anchor.hex` is a golden vector that both runtimes test against.

**Session anchor (kind 1).** The fields are `session_id`, `next_sequence`, `anchor_tick`, `state_digest?`, `transcript_digest`, `snapshot_digest?`, `principal?`, `issued_at_unix_ms` and `expires_at_unix_ms?`.
- A **genesis anchor** has no snapshot. The segment that follows must start with `InitSession(session_id)`, at sequence 0, with the zero transcript.
- **Later anchors** name a server-side **checkpoint**: a `WGQS` snapshot taken with `capture_snapshot` / `TryCaptureSnapshot`. Taking a checkpoint processes no command, so it leaves the transcript untouched. Its `sequence` is the next expected command, and its transcript covers every command before it.
- `resume_from_snapshot` / `TryResumeFromSnapshot` continues an `Unbound` sequencer from a checkpoint with the same sequence, tick and transcript. The client keeps playing without restoring, and the server's transcript stays bit-identical to the client's.

**Segment upload (`WGQU`).** On reconnect, the client sends the following, encoded as `"WGQU" | spec_version | anchor_record | claimed_state_digest | claimed_transcript_digest | WGQI command stream`. The stream may not bundle artifacts.
- The signed anchor it started from.
- The commands it ran since then.
- Its current state digest (`current_state_digest` / `ComputeCurrentStateDigest`).
- Its current rolling transcript digest.

**Validation (`ValidationAuthority::validate_segment`).** The authority replays the upload on a fresh sequencer over the server's trusted artifact store. That sequencer must use the client's `QueueSequencerOptions`, because they affect the transcript. Checks, in order (rejection code in brackets):
1. The anchor's MAC and kind (`InvalidAnchorSignature`) and its expiry (`AnchorExpired`).
2. Policy:
   - commands are consecutive from `next_sequence` (`SequenceGap`);
   - no tick earlier than the anchor (`ClockBeforeAnchor`);
   - the optional **clock envelope**: no tick beyond `anchor_tick + elapsed_wall_seconds × ticks_per_second + skew` (`ClockAheadOfWallTime`);
   - no `RestoreSnapshot`, and no `InitSession` outside the genesis segment (`ForbiddenCommand`);
   - every domain command's `actor_id` equals the anchor's `principal` (`ActorMismatch`);
   - a segment size limit (`SegmentTooLarge`).
3. Starting point:
   - a genesis segment must start with `InitSession` for the anchored session (`GenesisMustInitSession`);
   - otherwise, the checkpoint must match every field of the anchor, then the server resumes from it (`AnchorSnapshotMissing`, `AnchorSnapshotMismatch`, `AnchorRestoreFailed`).
4. The replay itself: no lifecycle or trap fault (`ReplayFault`), and the session must be the anchored one, still Active (`SessionMismatch`, `SegmentIncomplete`). Domain rejections are legitimate gameplay and are allowed.
5. The server takes a checkpoint, and its transcript and state digest must equal the client's claims (`TranscriptMismatch`, `StateMismatch`).

**Validation receipt (kind 2).** The receipt is signed and returned whether the segment passed or not. It holds `session_id`, `anchor_digest`, `first_sequence`, `end_sequence`, `final_tick`, the verdict, `rejection_code`, `rejection_message`, `final_state_digest?`, `final_transcript_digest`, `next_anchor_digest?` and `issued_at_unix_ms`.
- **Accepted:** the authority also signs the **next anchor** and returns the new checkpoint. The server stores the checkpoint under its `snapshot_digest` and passes it back with the next upload.
- **Chain:** `anchor_digest` → receipt → `next_anchor_digest`, so a session's validated history forms a chain of signed, linked records.
- Rejection codes are the same in both runtimes; rejection messages are informational.

**Catalog signature (kind 3).** The body is `game_id`, `manifest_digest` (SHA-256 of the exact bytes of `catalog.json`) and `issued_at_unix_ms`.
- The manifest already pins the SHA-256 of every logic component and data pack, so the signature covers the whole catalog.
- The publishing pipeline writes `catalog.json.sig` with `ArtifactCatalog::sign_manifest` / `SignManifest`.
- Validation servers load the catalog with `load_signed` / `LoadSigned` (or the directory variants), which reject an unsigned, re-signed or edited manifest before reading any artifact.
- Because HMAC needs the secret to verify, catalog signatures protect the path from the publishing pipeline to the validation servers, not to clients. Clients still verify every artifact against the manifest's digests.

---

## 6. Cross-Runtime Determinism Specification

To guarantee identical outcomes across independent **.NET**, **Rust**, and **C** runtimes on `x86_64`, `ARM64`, Windows, Linux, macOS, iOS, and Android, every conforming runtime MUST enforce the following rules:

### 6.1 WebAssembly Feature Gate

| Feature / Proposal | Requirement | Rationale |
| :--- | :--- | :--- |
| Core WASM 1.0 + `mutable-globals`, `sign-extension`, `nontrapping-fptoint`, `bulk-memory`, `multi-value`, `reference-types` | **Required** | Standard deterministic compilation output of modern Rust, C/C++, C#, and Go toolchains. |
| Component Model & Canonical ABI | **Required** | Enables zero-wire-serialization `structured-value` and lifecycle boundary calls. |
| Fixed-width `simd128` | **Optional (Profile-Flagged)** | Allowed only when enabled in `ExecutionProfile` *and* float lane NaN canonicalization is active. |
| `relaxed-simd` | **Strictly Rejected** | Hardware-dependent rounding, FMA precision, and lane selection across x86 SSE/AVX vs ARM NEON. |
| `threads` / Shared Linear Memory / Atomics | **Strictly Rejected** | Nondeterministic scheduling and memory races. |
| Any WASI or Ambient Host Imports | **Strictly Rejected** | Prevents clock, entropy, filesystem, or OS environment leakage. |

### 6.2 Floating-Point & Math Determinism

1. **Mandatory NaN Canonicalization**: Whenever any WASM `f32` or `f64` instruction (`+`, `-`, `*`, `/`, `sqrt`, `min`, `max`, `simd` float ops) produces a `NaN`, the runtime MUST rewrite the result bits to the canonical positive quiet NaN:
   - `f32`: `0x7fc00000`
   - `f64`: `0x7ff8000000000000`
   This eliminates `NaN` sign/payload divergence if guest code inspects float bits (`i32.reinterpret_f32`), serializes floats into snapshots, or hashes memory.
2. **Guest-Embedded Transcendental Math**: Guest components MUST NOT import host math functions. Any `sin`, `cos`, `atan2`, `pow`, or `exp` routine must be compiled inside the guest WASM binary (e.g., deterministic `libm` or fixed-point math tables), which executes deterministically once NaN canonicalization is active.
3. **Domain Guidance**: Physics, economy, and simulation state SHOULD prefer integer or deterministic fixed-point (`s64` Q32.32) arithmetic, treating canonicalized IEEE-754 floats as defense-in-depth.

### 6.3 Deterministic Resource & Execution Profile

Because `memory.grow` returning `-1` (failure) vs succeeding is observable by guest code (for example, triggering garbage collection or error paths), every session pins an explicit **`ExecutionProfile`** in `InitSession`:

- `max_linear_memory_pages: u32` — Exact ceiling in 64 KiB WASM pages (e.g., `1024` pages = 64 MiB). Runtimes MUST pre-check against this exact limit on `memory.grow` regardless of available host RAM.
- `max_table_elements: u32` — Exact ceiling on `table.grow`.
- `max_value_arena_nodes: u32` — Maximum `value-node` count per `structured-value` (e.g., `65,536`).
- `max_wasm_call_depth: u32` — Deterministic WASM function call-frame depth limit (enforced via bytecode instrumentation or interpreter stack counter rather than host OS native `SIGSEGV` guard pages, whose size varies across JITs and OSes).
- `max_zero_tick_cascades: u32` — Maximum consecutive `event-schedule::after-ticks(0)` returns permitted at a single tick before faulting with `ZeroTickCascadeLimitExceeded` (prevents same-tick livelock).
- `max_events_per_advance: u32` — Maximum autonomous `step-next-event` invocations permitted between two consecutive queue commands before faulting with `EventSpanLimitExceeded` (bounds replay cost across huge tick jumps).
- `fuel_per_call: option<u64>` — When `Some(limit)`, counts **canonical pre-compilation WebAssembly instructions** per guest invocation (`apply-command`, `step-next-event`, lifecycle calls) via deterministic bytecode metering or interpreter step counting—never native CPU cycles or wall-clock time. Operational wall-clock watchdogs on servers are permitted solely to abort DoS stalls as host-level operational aborts (`HostAborted`), never as deterministic in-stream outcomes.

### 6.4 Canonical Hashing Specification

All cryptographic digests (`content-digest`, `state-digest`, `snapshot_hash`, `transcript_hash`) use **SHA-256** with domain-separated prefixes (`"WGQ-CMD\x01"`, `"WGQ-RSP\x01"`, `"WGQ-VAL\x01"`, `"WGQ-SNP\x01"`, `"WGQ-TRN\x01"`):

- Integers are encoded in fixed-width **little-endian** byte order.
- Variable-length strings and byte lists are preceded by a `u32` little-endian byte length.
- `f32` and `f64` values have NaN bit-patterns normalized (`0x7fc00000` / `0x7ff8000000000000`) prior to little-endian encoding; `-0.0` and `+0.0` retain distinct IEEE-754 sign bits (`0x80000000` vs `0x00000000`).

---

## 7. Data Specifications Architecture

While byte-level wire schemas are detailed in dedicated data specifications, the system architecture establishes strict structural contracts for all three persistent artifacts:

### 7.1 Input Command Queue
- Append-only sequence of length-framed, versioned `CommandEnvelope` records (`magic: "WGQI"`, `spec_version: u16`).
- Each envelope carries `(sequence: u64, logical_tick: u64, command_variant)` where `command_variant` is one of the ten host/domain command types in §5.1 (including `AdvanceClock` to flush due autonomous events up to session sync time when no trailing player action occurred).
- Supports stream slicing from any `anchor_seq` onward, plus optional **Self-Contained Archive Bundling** (prepending a content-addressed Artifact Section mapping `sha256-digest -> bytes` for standalone replay files).

### 7.2 Output Response Queue
- Append-only sequence of `ResponseEnvelope` records (`magic: "WGQO"`, `spec_version: u16`) strictly `1:1` ordered with Input Command `sequence`.
- Each record contains:
  - `sequence: u64`
  - `scheduled_steps: list<(tick: u64, events: list<domain-event>)>` — ordered log of autonomous `step-next-event` batches that fired while fast-forwarding up to `logical_tick`
  - `outcome_status`: `Applied` | `DomainRejected` | `LifecycleFault` | `TrapFault`
  - `payload`: `command-outcome` (structured response + ordered `domain-event` list), control acknowledgment, rejection record, or canonical trap code
  - `next_event_tick: option<u64>` — active absolute next-event horizon after processing `sequence`
  - `post_state_digest: option<sha256-digest>` (populated on checkpoint intervals, `LoadLogic`/`UpgradeLogic`, or debug trace mode)
  - `rolling_transcript_digest: sha256-digest` ($H_{\text{seq}}$)

### 7.3 State Snapshots
- Self-describing, immutable checkpoint envelope (`magic: "WGQS"`, `spec_version: u16`):
  - **Lineage Header**: `session_id`, `sequence`, `logical_tick`, `next_event_tick: option<u64>`, `execution_profile`, `rolling_transcript_digest`.
  - **Component & Data Bindings**: `logic_digest: sha256-digest`, `logic_version: semver`, and ordered `static_data_manifest: list<(namespace, mode, sha256-digest)>`.
  - **Guest Payload**: `state-snapshot` (`schema-version`, `tick`, `schedule: event-schedule`, `state-digest`, `structured-state`, `auxiliary-blob`).
  - **Envelope Integrity**: Outer `snapshot_digest: sha256-digest` covering header + bindings + guest payload.

---

## 8. Independent Native Runtimes & Conformance Strategy

`WasmGameQueue` specifies three independent native host runtimes—**Rust**, **.NET**, and **C**—allowing every target game engine and backend stack to embed the queue runner natively without mandatory cross-language FFI bridges.

| Runtime | Primary Target Environments | Execution Engine Architecture |
| :--- | :--- | :--- |
| **Rust Runtime** | High-throughput validation microservices, CLI replay/bisect tooling, Bevy/Rust clients. | Native Rust sequencer & canonical hasher paired with a Component Model engine (`wasmtime` with Cranelift NaN canonicalization & deterministic pooling allocator on servers, or `wasmi` deterministic interpreter mode). |
| **.NET Runtime** | Unity, Godot C#, MonoGame clients; ASP.NET Core / Orleans validation servers. | Idiomatic C#/.NET sequencer (`Span<T>` zero-copy frame decoding, `System.Security.Cryptography.SHA256`) paired with a .NET WASM engine + Canonical ABI lifter/lowerer enforcing identical NaN canonicalization and page caps. |
| **C Runtime** | Unreal Engine, custom C/C++ engines, mobile (`iOS`/`Android`), and consoles where JIT compilation is prohibited by OS policy. | Portable C11/C17 library with custom allocator hooks (`wgq_allocator_t`), zero global mutable state, deterministic bytecode interpreter / AOT execution engine, and generated C Canonical ABI host adapter. |

### Cross-Runtime Determinism Conformance Suite

Because the three runtimes do not share implementation code, conformance is enforced continuously via a language-agnostic **Golden Vector Suite**:

1. **Determinism Torture Components (`.wasm`)**:
   - Floating-point NaN propagation, `-0.0` vs `+0.0`, `f32`/`f64` boundary conversions, and software `libm` stress tests.
   - `memory.grow` exact boundary exhaustion and recovery paths.
   - Canonical Trap verification (`unreachable`, OOB load/store, div-by-zero, call-depth limit, deterministic opcode fuel exhaustion).
   - Sparse-time `event-schedule` fast-forward vectors: multi-million-tick quiescent jumps (`none-scheduled`), chained discrete horizons (`after-ticks(delta)`), same-tick tie-breaking (`ev_tick == cmd.tick`), `after-ticks(0)` cascade ceilings, and snapshot-mid-timer transparency.
   - Complex `structured-value` DAG lifting/lowering and Unicode/map-sorting edge cases.
   - Multi-step GaaS live-ops streams (`LoadLogic v1.0` $\rightarrow$ `LoadStaticData` $\rightarrow$ sparse commands & scheduled events $\rightarrow$ `LoadStaticData overlay` $\rightarrow$ `CreateSnapshot` $\rightarrow$ `UpgradeLogic v2.0` $\rightarrow$ `RestoreSnapshot`).
2. **Matrix Verification**: Every test vector supplies an Input Archive (`WGQI` + inline artifacts) and asserts exact byte-for-byte equality of the emitted `WGQO` Response Queue, `WGQS` State Snapshots, and `SHA-256` transcript hashes across **.NET**, **Rust**, and **C** on both `x86_64` and `ARM64`.
