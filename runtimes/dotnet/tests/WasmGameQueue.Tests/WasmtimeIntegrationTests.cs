using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sequencer;
using WasmGameQueue.Runtime.Validation;
using WasmGameQueue.Runtime.Wasmtime;
using Wasmtime;
using Xunit;

namespace WasmGameQueue.Tests;

public sealed class WasmtimeIntegrationTests
{
    [Fact]
    public void WasmtimeSandbox_ExecutesRealWebAssemblyComponent_WithSparseFastForwardAndSnapshot()
    {
        byte[] componentBytes = Module.ConvertText(BuildRealGuestComponentWat());

        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        Sha256Digest logicDigest = store.RegisterLogicComponent(componentBytes, markTrusted: true);
        var sandboxFactory = new WasmtimeComponentSandboxFactory();

        using var sequencer = new QueueSequencer(
            store,
            sandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });

        IReadOnlyList<ResponseEnvelope> responses = sequencer.ProcessQueue([
            new(0, 0, new InitSessionCommand("wasmtime-e2e", 777UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(logicDigest)),
            // Normal command at tick 100: increments guest state by +1 and schedules an autonomous timer at +250 (= tick 350)!
            new(2, 100, new DomainQueueCommand("p1", "queue-timer", StructuredValue.Empty)),
            // Sparse jump to tick 50,000: Wasmtime steps tick 350 once (+10 to state, transitions to none-scheduled),
            // skips 49,650 ticks, then runs command (+1 to state) -> total state = 777 (seed) + 1 + 10 + 1 = 789!
            new(3, 50_000, new DomainQueueCommand("p1", "ping", StructuredValue.Empty)),
            new(4, 50_000, new CreateSnapshotCommand()),
        ]);

        Assert.All(responses, r => Assert.Equal(OutcomeStatus.Applied, r.Status));

        var loadAck = Assert.IsType<ControlAckPayload>(responses[1].Payload);
        Assert.Equal("wat-demo", loadAck.Component!.GameId);
        Assert.Equal(new SemVer(1, 0, 0), loadAck.Component.LogicVersion);

        Assert.Equal(350UL, responses[2].NextEventTick);

        // At tick 50,000, exactly one autonomous step fired at tick 350!
        Assert.Single(responses[3].ScheduledSteps);
        Assert.Equal(350UL, responses[3].ScheduledSteps[0].Tick);
        Assert.Equal("timer.fired", responses[3].ScheduledSteps[0].Events[0].EventKind);

        var applied = Assert.IsType<DomainAppliedPayload>(responses[3].Payload);
        Assert.Equal(789L, applied.Response.Nodes[0].AsScalar().AsS64());

        // Restore the snapshot exported from real Wasmtime linear memory into a second Wasmtime sequencer
        // and verify bit-for-bit identical state digest and replay!
        Sha256Digest snapDigest = Assert.IsType<ControlAckPayload>(responses[4].Payload).SnapshotDigest!.Value;

        using var restoredSequencer = new QueueSequencer(
            store,
            sandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });

        IReadOnlyList<ResponseEnvelope> restoredResponses = restoredSequencer.ProcessQueue([
            new(5, 50_000, new RestoreSnapshotCommand(snapDigest)),
            new(6, 60_000, new DomainQueueCommand("p1", "ping", StructuredValue.Empty)),
        ]);

        Assert.Equal(OutcomeStatus.Applied, restoredResponses[0].Status);
        Assert.Equal(responses[4].PostStateDigest, restoredResponses[0].PostStateDigest);

        var postRestoreApplied = Assert.IsType<DomainAppliedPayload>(restoredResponses[1].Payload);
        Assert.Equal(790L, postRestoreApplied.Response.Nodes[0].AsScalar().AsS64());
    }

    [Fact]
    public void WasmtimeSandbox_MapsDomainRejection_UnreachableTrap_AndFuelExhaustionDeterministically()
    {
        byte[] componentBytes = Module.ConvertText(BuildRealGuestComponentWat());

        var store = new ContentAddressedArtifactStore();
        Sha256Digest logicDigest = store.RegisterLogicComponent(componentBytes);
        var sandboxFactory = new WasmtimeComponentSandboxFactory();

        // 1. DomainRejection ("reject") keeps session Active and preserves state hash!
        using (var seq = new QueueSequencer(store, sandboxFactory, new QueueSequencerOptions { EmitStateHashEveryCommand = true }))
        {
            IReadOnlyList<ResponseEnvelope> res = seq.ProcessQueue([
                new(0, 0, new InitSessionCommand("rej-test", 100UL, ExecutionProfile.Default, StructuredValue.Empty)),
                new(1, 0, new LoadLogicCommand(logicDigest)),
                new(2, 10, new DomainQueueCommand("p1", "reject", StructuredValue.Empty)),
            ]);

            Assert.Equal(OutcomeStatus.DomainRejected, res[2].Status);
            var rej = Assert.IsType<DomainRejectedPayload>(res[2].Payload);
            Assert.Equal("RULE_DENIED", rej.Rejection.Code);
            Assert.Equal(res[1].PostStateDigest, res[2].PostStateDigest);
            Assert.Equal(SequencerState.Active, seq.State);
        }

        // 2. Fuel exhaustion ("spin") maps deterministically to CanonicalTrapCode.OutOfFuel!
        using (var seq = new QueueSequencer(store, sandboxFactory))
        {
            var tightFuelProfile = ExecutionProfile.Default with { FuelPerCall = 5_000 };
            IReadOnlyList<ResponseEnvelope> res = seq.ProcessQueue([
                new(0, 0, new InitSessionCommand("fuel-test", 100UL, tightFuelProfile, StructuredValue.Empty)),
                new(1, 0, new LoadLogicCommand(logicDigest)),
                new(2, 10, new DomainQueueCommand("p1", "spin", StructuredValue.Empty)),
            ]);

            Assert.Equal(OutcomeStatus.TrapFault, res[2].Status);
            var trap = Assert.IsType<TrapFaultPayload>(res[2].Payload);
            Assert.Equal(CanonicalTrapCode.OutOfFuel, trap.TrapCode);
            Assert.Equal(SequencerState.Faulted, seq.State);
        }

        // 3. WASM unreachable ("trap") maps deterministically to CanonicalTrapCode.Unreachable!
        using (var seq = new QueueSequencer(store, sandboxFactory))
        {
            IReadOnlyList<ResponseEnvelope> res = seq.ProcessQueue([
                new(0, 0, new InitSessionCommand("trap-test", 100UL, ExecutionProfile.Default, StructuredValue.Empty)),
                new(1, 0, new LoadLogicCommand(logicDigest)),
                new(2, 10, new DomainQueueCommand("p1", "trap", StructuredValue.Empty)),
            ]);

            Assert.Equal(OutcomeStatus.TrapFault, res[2].Status);
            var trap = Assert.IsType<TrapFaultPayload>(res[2].Payload);
            Assert.Equal(CanonicalTrapCode.Unreachable, trap.TrapCode);
            Assert.Equal(SequencerState.Faulted, seq.State);
        }
    }

    [Fact]
    public void WasmDeterministicValidator_RejectsWasiImportsAndSharedMemory()
    {
        byte[] wasiCoreWasm = Module.ConvertText("""
            (module
              (import "wasi_snapshot_preview1" "random_get" (func (param i32 i32) (result i32)))
            )
            """);

        Assert.False(WasmDeterministicValidator.TryValidate(wasiCoreWasm, out LifecycleFailure? wasiErr));
        Assert.Equal("ForbiddenWasiImport", wasiErr!.Code);

        byte[] componentWithHostImport = Module.ConvertText("""
            (component
              (import "wasi:random" (func))
            )
            """);

        Assert.False(WasmDeterministicValidator.TryValidate(componentWithHostImport, out LifecycleFailure? compErr));
        Assert.Equal("ForbiddenHostImport", compErr!.Code);
    }

    [Fact]
    public void WasmtimeSandbox_EnforcesCraneliftNaNCanonicalization_OnRuntimeFloatOperations()
    {
        // Guest computes 0.0 / 0.0 and sqrt(-1.0) at runtime (non-constant folded),
        // reinterprets raw IEEE-754 bits as i64 inside WASM linear memory, and verifies
        // Cranelift rewrote both NaNs to canonical quiet NaN 0x7ff8_0000_0000_0000!
        using Config cfg = WasmtimeComponentSandboxFactory.CreateDeterministicConfig(ExecutionProfile.Default);
        using var engine = new Engine(cfg);
        using var store = new Store(engine);
        store.Fuel = 100_000;
        using var module = Module.FromText(engine, "nan-check", """
            (module
              (func (export "div_zero_bits") (param $z f64) (result i64)
                (i64.reinterpret_f64 (f64.div (local.get $z) (local.get $z))))
              (func (export "sqrt_neg_bits") (param $neg f64) (result i64)
                (i64.reinterpret_f64 (f64.sqrt (local.get $neg))))
            )
            """);
        using var linker = new Linker(engine);
        Instance inst = linker.Instantiate(store, module);

        Func<double, long> divZero = inst.GetFunction<double, long>("div_zero_bits")!;
        Func<double, long> sqrtNeg = inst.GetFunction<double, long>("sqrt_neg_bits")!;

        Assert.Equal(unchecked((long)ScalarValue.CanonicalQuietNaNF64Bits), divZero(0.0));
        Assert.Equal(unchecked((long)ScalarValue.CanonicalQuietNaNF64Bits), sqrtNeg(-1.0));
    }

    /// <summary>
    /// Builds a genuine WebAssembly Component in Component WAT implementing the complete
    /// <c>wasm-game-queue:core/guest-logic@0.1.0</c> Canonical ABI interface!
    /// </summary>
    internal static string BuildRealGuestComponentWat() => """
        (component
          (component $iface
            (core module $m
              (memory (export "memory") 2)

              ;; Bump allocator starting at 0x4000 for Canonical ABI cabi_realloc
              (global $heap (mut i32) (i32.const 16384))
              ;; Simulation state globals
              (global $counter (mut i64) (i64.const 0))
              (global $has_timer (mut i32) (i32.const 0))
              (global $timer_tick (mut i64) (i64.const 0))

              ;; Static strings in low linear memory:
              ;; 0x0100 (256): "wat-demo" (len 8)
              ;; 0x0120 (288): "timer.fired" (len 11)
              ;; 0x0140 (320): "RULE_DENIED" (len 11)
              ;; 0x0160 (352): "Rejected by guest" (len 17)
              (data (i32.const 256) "wat-demo")
              (data (i32.const 288) "timer.fired")
              (data (i32.const 320) "RULE_DENIED")
              (data (i32.const 352) "Rejected by guest")

              (func (export "cabi_realloc") (param $old_ptr i32) (param $old_size i32) (param $align i32) (param $new_size i32) (result i32)
                (local $aligned i32)
                (local.set $aligned
                  (i32.and
                    (i32.add (global.get $heap) (i32.sub (local.get $align) (i32.const 1)))
                    (i32.xor (i32.sub (local.get $align) (i32.const 1)) (i32.const -1))))
                (global.set $heap (i32.add (local.get $aligned) (local.get $new_size)))
                (local.get $aligned)
              )

              (func $alloc_counter_value_node (result i32)
                (local $ptr i32)
                (local.set $ptr (call $alloc24))
                (i32.store8 (local.get $ptr) (i32.const 0))          ;; value-node::scalar
                (i32.store8 offset=8 (local.get $ptr) (i32.const 3)) ;; scalar-value::s64-val
                (i64.store offset=16 (local.get $ptr) (global.get $counter))
                (local.get $ptr)
              )

              (func $alloc24 (result i32)
                (local $aligned i32)
                (local.set $aligned
                  (i32.and
                    (i32.add (global.get $heap) (i32.const 7))
                    (i32.const -8)))
                (global.set $heap (i32.add (local.get $aligned) (i32.const 24)))
                (local.get $aligned)
              )

              (func (export "describe") (result i32)
                (i32.store (i32.const 2048) (i32.const 256))
                (i32.store (i32.const 2052) (i32.const 8))
                (i32.store (i32.const 2056) (i32.const 1))
                (i32.store (i32.const 2060) (i32.const 0))
                (i32.store (i32.const 2064) (i32.const 0))
                (i32.store (i32.const 2068) (i32.const 1))
                (i32.store (i32.const 2072) (i32.const 0))
                (i32.store (i32.const 2076) (i32.const 0))
                (i32.const 2048)
              )

              (func $write_ok_schedule (param $now i64) (result i32)
                (i32.store8 (i32.const 2048) (i32.const 0))
                (if (global.get $has_timer)
                  (then
                    (i32.store8 (i32.const 2056) (i32.const 1))
                    (i64.store (i32.const 2064) (i64.sub (global.get $timer_tick) (local.get $now))))
                  (else
                    (i32.store8 (i32.const 2056) (i32.const 0))
                    (i64.store (i32.const 2064) (i64.const 0))))
                (i32.const 2048)
              )

              (func (export "init-session")
                (param $sid_ptr i32) (param $sid_len i32) (param $seed i64)
                (param $tick i64) (param $seq i64) (param $p_ptr i32) (param $p_len i32)
                (result i32)
                (global.set $counter (local.get $seed))
                (global.set $has_timer (i32.const 0))
                (global.set $timer_tick (i64.const 0))
                (call $write_ok_schedule (local.get $tick))
              )

              (func (export "apply-static-data")
                (param $tick i64) (param $seq i64)
                (param $ns_ptr i32) (param $ns_len i32)
                (param $maj i32) (param $min i32) (param $pat i32)
                (param $w0 i64) (param $w1 i64) (param $w2 i64) (param $w3 i64)
                (param $mode i32) (param $pay_ptr i32) (param $pay_len i32)
                (result i32)
                (call $write_ok_schedule (local.get $tick))
              )

              (func (export "remove-static-data")
                (param $tick i64) (param $seq i64) (param $ns_ptr i32) (param $ns_len i32)
                (result i32)
                (call $write_ok_schedule (local.get $tick))
              )

              (func (export "step-next-event") (param $tick i64) (result i32)
                (local $ev_ptr i32)
                (global.set $counter (i64.add (global.get $counter) (i64.const 10)))
                (global.set $has_timer (i32.const 0))
                (global.set $timer_tick (i64.const 0))

                (local.set $ev_ptr (call $alloc24))
                (i32.store (local.get $ev_ptr) (i32.const 288))
                (i32.store offset=4 (local.get $ev_ptr) (i32.const 11))
                (i32.store offset=8 (local.get $ev_ptr) (i32.const 0))
                (i32.store offset=12 (local.get $ev_ptr) (i32.const 0))

                (i32.store8 (i32.const 2048) (i32.const 0))
                (i32.store (i32.const 2056) (local.get $ev_ptr))
                (i32.store (i32.const 2060) (i32.const 1))
                (i32.store8 (i32.const 2064) (i32.const 0))
                (i64.store (i32.const 2072) (i64.const 0))
                (i32.const 2048)
              )

              (func (export "apply-command")
                (param $tick i64) (param $seq i64)
                (param $act_disc i32) (param $act_ptr i32) (param $act_len i32)
                (param $kind_ptr i32) (param $kind_len i32)
                (param $pay_ptr i32) (param $pay_len i32)
                (result i32)
                (local $ch i32)
                (local $node_ptr i32)

                (local.set $ch (i32.load8_u (local.get $kind_ptr)))

                (if (i32.eq (local.get $ch) (i32.const 116))
                  (then (unreachable)))

                (if (i32.eq (local.get $ch) (i32.const 115))
                  (then
                    (loop $spin
                      (br $spin))))

                (if (i32.eq (local.get $ch) (i32.const 114))
                  (then
                    (i32.store8 (i32.const 2048) (i32.const 1))
                    (i32.store (i32.const 2056) (i32.const 320))
                    (i32.store (i32.const 2060) (i32.const 11))
                    (i32.store (i32.const 2064) (i32.const 352))
                    (i32.store (i32.const 2068) (i32.const 17))
                    (i32.store (i32.const 2072) (i32.const 0))
                    (i32.store (i32.const 2076) (i32.const 0))
                    (return (i32.const 2048))))

                (global.set $counter (i64.add (global.get $counter) (i64.const 1)))

                (if (i32.eq (local.get $ch) (i32.const 113))
                  (then
                    (global.set $has_timer (i32.const 1))
                    (global.set $timer_tick (i64.add (local.get $tick) (i64.const 250)))))

                (local.set $node_ptr (call $alloc_counter_value_node))
                (i32.store8 (i32.const 2048) (i32.const 0))
                (i32.store (i32.const 2056) (local.get $node_ptr))
                (i32.store (i32.const 2060) (i32.const 1))
                (i32.store (i32.const 2064) (i32.const 0))
                (i32.store (i32.const 2068) (i32.const 0))
                (if (global.get $has_timer)
                  (then
                    (i32.store8 (i32.const 2072) (i32.const 1))
                    (i64.store (i32.const 2080) (i64.sub (global.get $timer_tick) (local.get $tick))))
                  (else
                    (i32.store8 (i32.const 2072) (i32.const 0))
                    (i64.store (i32.const 2080) (i64.const 0))))
                (i32.const 2048)
              )

              (func $compute_hash_internal (result i32)
                (i64.store (i32.const 2304) (i64.xor (global.get $counter) (i64.const 0x9e3779b97f4a7c15)))
                (i64.store (i32.const 2312) (global.get $timer_tick))
                (i64.store (i32.const 2320) (i64.extend_i32_u (global.get $has_timer)))
                (i64.store (i32.const 2328) (i64.const 0x517cc1b727220a95))
                (i32.const 2304)
              )

              (func (export "compute-state-hash") (result i32)
                (call $compute_hash_internal)
              )

              (func (export "export-state") (param $tick i64) (result i32)
                (local $blob_ptr i32)
                (local $h_ptr i32)
                (local.set $blob_ptr (call $alloc24))
                (i64.store (local.get $blob_ptr) (global.get $counter))
                (i64.store offset=8 (local.get $blob_ptr) (i64.extend_i32_u (global.get $has_timer)))
                (i64.store offset=16 (local.get $blob_ptr) (global.get $timer_tick))
                (local.set $h_ptr (call $compute_hash_internal))

                (i32.store8 (i32.const 2048) (i32.const 0))
                (i32.store (i32.const 2056) (i32.const 1))
                (i32.store (i32.const 2060) (i32.const 0))
                (i32.store (i32.const 2064) (i32.const 0))
                (i64.store (i32.const 2072) (local.get $tick))
                (if (global.get $has_timer)
                  (then
                    (i32.store8 (i32.const 2080) (i32.const 1))
                    (i64.store (i32.const 2088) (i64.sub (global.get $timer_tick) (local.get $tick))))
                  (else
                    (i32.store8 (i32.const 2080) (i32.const 0))
                    (i64.store (i32.const 2088) (i64.const 0))))
                (i64.store (i32.const 2096) (i64.load (local.get $h_ptr)))
                (i64.store (i32.const 2104) (i64.load offset=8 (local.get $h_ptr)))
                (i64.store (i32.const 2112) (i64.load offset=16 (local.get $h_ptr)))
                (i64.store (i32.const 2120) (i64.load offset=24 (local.get $h_ptr)))
                (i32.store (i32.const 2128) (i32.const 0))
                (i32.store (i32.const 2132) (i32.const 0))
                (i32.store (i32.const 2136) (local.get $blob_ptr))
                (i32.store (i32.const 2140) (i32.const 24))
                (i32.const 2048)
              )

              (func (export "import-state")
                (param $maj i32) (param $min i32) (param $pat i32)
                (param $tick i64)
                (param $sched_disc i32) (param $sched_delta i64)
                (param $w0 i64) (param $w1 i64) (param $w2 i64) (param $w3 i64)
                (param $ss_ptr i32) (param $ss_len i32)
                (param $blob_ptr i32) (param $blob_len i32)
                (result i32)
                (global.set $counter (i64.load (local.get $blob_ptr)))
                (global.set $has_timer (i32.wrap_i64 (i64.load offset=8 (local.get $blob_ptr))))
                (global.set $timer_tick (i64.load offset=16 (local.get $blob_ptr)))
                (call $write_ok_schedule (local.get $tick))
              )

              (func (export "migrate-state") (param $arg_ptr i32) (result i32)
                (local $tick i64)
                (local.set $tick (i64.load (local.get $arg_ptr)))
                (call $write_ok_schedule (local.get $tick))
              )
            )

            (core instance $mi (instantiate $m))
            (alias core export $mi "memory" (core memory $mem))
            (alias core export $mi "cabi_realloc" (core func $realloc))

            ;; Export every WIT nominal type so the exported interface instance is closed & self-contained!
            (type $t-sha256 (record (field "w0" u64) (field "w1" u64) (field "w2" u64) (field "w3" u64)))
            (export $sha256-digest "sha256-digest" (type $t-sha256))

            (type $t-semver (record (field "major" u32) (field "minor" u32) (field "patch" u32)))
            (export $semver "semver" (type $t-semver))

            (type $bytes-list (list u8))
            (type $t-scalar (variant
              (case "none-val")
              (case "bool-val" bool)
              (case "s32-val" s32)
              (case "s64-val" s64)
              (case "u32-val" u32)
              (case "u64-val" u64)
              (case "f32-val" f32)
              (case "f64-val" f64)
              (case "str-val" string)
              (case "bytes-val" $bytes-list)))
            (export $scalar-value "scalar-value" (type $t-scalar))

            (type $t-field (record (field "key" string) (field "node-index" u32)))
            (export $field-entry "field-entry" (type $t-field))

            (type $opt-u32 (option u32))
            (type $t-tagged (record (field "tag" string) (field "payload-index" $opt-u32)))
            (export $tagged-entry "tagged-entry" (type $t-tagged))

            (type $u32-list (list u32))
            (type $field-list (list $field-entry))
            (type $t-vnode (variant
              (case "scalar" $scalar-value)
              (case "sequence" $u32-list)
              (case "mapping" $field-list)
              (case "tagged" $tagged-entry)))
            (export $value-node "value-node" (type $t-vnode))

            (type $node-list (list $value-node))
            (type $t-sval (record (field "nodes" $node-list)))
            (export $structured-value "structured-value" (type $t-sval))

            (type $t-clock (record (field "tick" u64) (field "sequence" u64)))
            (export $logical-clock "logical-clock" (type $t-clock))

            (type $t-sched (variant (case "none-scheduled") (case "after-ticks" u64)))
            (export $event-schedule "event-schedule" (type $t-sched))

            (type $t-init (record
              (field "session-id" string)
              (field "initial-seed" u64)
              (field "clock" $logical-clock)
              (field "params" $structured-value)))
            (export $session-init "session-init" (type $t-init))

            (type $t-mode (enum "replace-all" "overlay"))
            (export $data-load-mode "data-load-mode" (type $t-mode))

            (type $t-pack (record
              (field "namespace" string)
              (field "schema-version" $semver)
              (field "content-digest" $sha256-digest)
              (field "mode" $data-load-mode)
              (field "payload" $structured-value)))
            (export $static-data-pack "static-data-pack" (type $t-pack))

            (type $opt-string (option string))
            (type $t-dcmd (record
              (field "clock" $logical-clock)
              (field "actor-id" $opt-string)
              (field "command-kind" string)
              (field "payload" $structured-value)))
            (export $domain-command "domain-command" (type $t-dcmd))

            (type $t-dev (record (field "event-kind" string) (field "payload" $structured-value)))
            (export $domain-event "domain-event" (type $t-dev))

            (type $event-list (list $domain-event))
            (type $t-cout (record
              (field "response" $structured-value)
              (field "events" $event-list)
              (field "schedule" $event-schedule)))
            (export $command-outcome "command-outcome" (type $t-cout))

            (type $t-tout (record
              (field "events" $event-list)
              (field "schedule" $event-schedule)))
            (export $tick-outcome "tick-outcome" (type $t-tout))

            (type $t-drej (record
              (field "code" string)
              (field "message" string)
              (field "details" $structured-value)))
            (export $domain-rejection "domain-rejection" (type $t-drej))

            (type $t-lfail (record (field "code" string) (field "message" string)))
            (export $lifecycle-failure "lifecycle-failure" (type $t-lfail))

            (type $t-snap (record
              (field "schema-version" $semver)
              (field "tick" u64)
              (field "schedule" $event-schedule)
              (field "state-digest" $sha256-digest)
              (field "structured-state" $structured-value)
              (field "auxiliary-blob" $bytes-list)))
            (export $state-snapshot "state-snapshot" (type $t-snap))

            (type $t-desc (record
              (field "game-id" string)
              (field "logic-version" $semver)
              (field "state-schema-version" $semver)))
            (export $component-descriptor "component-descriptor" (type $t-desc))

            (type $res-sched (result $event-schedule (error $lifecycle-failure)))
            (type $res-tick (result $tick-outcome (error $lifecycle-failure)))
            (type $res-cmd (result $command-outcome (error $domain-rejection)))
            (type $res-snap (result $state-snapshot (error $lifecycle-failure)))

            (func $f-describe (result $component-descriptor)
              (canon lift (core func $mi "describe") (memory $mem) (realloc $realloc)))
            (func $f-init (param "config" $session-init) (result $res-sched)
              (canon lift (core func $mi "init-session") (memory $mem) (realloc $realloc)))
            (func $f-apply-data (param "clock" $logical-clock) (param "pack" $static-data-pack) (result $res-sched)
              (canon lift (core func $mi "apply-static-data") (memory $mem) (realloc $realloc)))
            (func $f-remove-data (param "clock" $logical-clock) (param "namespace" string) (result $res-sched)
              (canon lift (core func $mi "remove-static-data") (memory $mem) (realloc $realloc)))
            (func $f-step (param "tick" u64) (result $res-tick)
              (canon lift (core func $mi "step-next-event") (memory $mem) (realloc $realloc)))
            (func $f-cmd (param "cmd" $domain-command) (result $res-cmd)
              (canon lift (core func $mi "apply-command") (memory $mem) (realloc $realloc)))
            (func $f-hash (result $sha256-digest)
              (canon lift (core func $mi "compute-state-hash") (memory $mem)))
            (func $f-export (param "tick" u64) (result $res-snap)
              (canon lift (core func $mi "export-state") (memory $mem) (realloc $realloc)))
            (func $f-import (param "snapshot" $state-snapshot) (result $res-sched)
              (canon lift (core func $mi "import-state") (memory $mem) (realloc $realloc)))
            (func $f-migrate
              (param "clock" $logical-clock)
              (param "from-logic-version" $semver)
              (param "prior-state" $state-snapshot)
              (param "migration-params" $structured-value)
              (result $res-sched)
              (canon lift (core func $mi "migrate-state") (memory $mem) (realloc $realloc)))

            (export "describe" (func $f-describe))
            (export "init-session" (func $f-init))
            (export "apply-static-data" (func $f-apply-data))
            (export "remove-static-data" (func $f-remove-data))
            (export "step-next-event" (func $f-step))
            (export "apply-command" (func $f-cmd))
            (export "compute-state-hash" (func $f-hash))
            (export "export-state" (func $f-export))
            (export "import-state" (func $f-import))
            (export "migrate-state" (func $f-migrate))
          )

          (instance $inst (instantiate $iface))
          (export "wasm-game-queue:core/guest-logic@0.1.0" (instance $inst))
        )
        """;
}
