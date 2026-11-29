using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sandbox;
using WasmGameQueue.Runtime.Sequencer;
using Xunit;

namespace WasmGameQueue.Tests;

public sealed class SequencerSparseReplayTests
{
    [Fact]
    public void SparseCommands_FastForwardOnlyScheduledEvents_WithoutSingleTickStepping()
    {
        var store = new ContentAddressedArtifactStore();
        var sandbox = new SimulatedCraftingSandboxFactory();
        Sha256Digest v1Digest = store.RegisterLogicComponent("sim-v1"u8.ToArray());

        using var sequencer = new QueueSequencer(store, sandbox);

        CommandEnvelope[] commands =
        [
            new(0, 0, new InitSessionCommand("sparse-01", 42UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 100, new LoadLogicCommand(v1Digest)),
            // Schedules buff expiry at 100 + 250 = 350, and craft completion at 100 + 1000 = 1100
            new(2, 100, new DomainQueueCommand("p1", "start-work", StructuredValue.Empty)),
            // 432,000 ticks later! Only 2 scheduled events (350 and 1100) should step.
            new(3, 432_100, new DomainQueueCommand("p1", "query-gold", StructuredValue.Empty)),
        ];

        IReadOnlyList<ResponseEnvelope> responses = sequencer.ProcessQueue(commands);

        Assert.All(responses, r => Assert.Equal(OutcomeStatus.Applied, r.Status));
        Assert.Equal(2, sandbox.LastInstance!.StepCallTicks.Count);
        Assert.Equal([350UL, 1100UL], sandbox.LastInstance.StepCallTicks);

        ResponseEnvelope sparseResp = responses[3];
        Assert.Equal(2, sparseResp.ScheduledSteps.Count);
        Assert.Equal(350UL, sparseResp.ScheduledSteps[0].Tick);
        Assert.Equal("buff.expired", sparseResp.ScheduledSteps[0].Events[0].EventKind);
        Assert.Equal(1100UL, sparseResp.ScheduledSteps[1].Tick);
        Assert.Equal("craft.completed", sparseResp.ScheduledSteps[1].Events[0].EventKind);
        Assert.Null(sparseResp.NextEventTick);

        var applied = Assert.IsType<DomainAppliedPayload>(sparseResp.Payload);
        Assert.Equal(150L, applied.Response.Nodes[0].AsScalar().AsS64());
    }

    [Fact]
    public void SameTickTieBreaking_FiresScheduledEventBeforeCommandAtSameTick()
    {
        var store = new ContentAddressedArtifactStore();
        var sandbox = new SimulatedCraftingSandboxFactory();
        Sha256Digest v1Digest = store.RegisterLogicComponent("sim-v1"u8.ToArray());

        using var sequencer = new QueueSequencer(store, sandbox);

        CommandEnvelope[] commands =
        [
            new(0, 0, new InitSessionCommand("tie-01", 7UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 100, new LoadLogicCommand(v1Digest)),
            // Craft finishes at exact tick 1100 (+100 gold)
            new(2, 100, new DomainQueueCommand("p1", "start-craft-only", StructuredValue.Empty)),
            // Spend 100 gold at exact tick 1100 -> must succeed because craft completion at 1100 fires first!
            new(3, 1100, new DomainQueueCommand("p1", "spend-gold", StructuredValue.FromScalar(ScalarValue.S64(100)))),
        ];

        IReadOnlyList<ResponseEnvelope> responses = sequencer.ProcessQueue(commands);

        Assert.Equal(OutcomeStatus.Applied, responses[3].Status);
        Assert.Single(responses[3].ScheduledSteps);
        Assert.Equal(1100UL, responses[3].ScheduledSteps[0].Tick);
    }

    [Fact]
    public void SnapshotMidTimer_AndRestore_YieldsIdenticalStateAndEventCallTrace()
    {
        byte[] v1Bytes = "sim-v1"u8.ToArray();
        StructuredValue bonusPack = StructuredValue.FromScalar(ScalarValue.S64(25));

        // Run A: uninterrupted session
        var storeA = new ContentAddressedArtifactStore();
        var sandboxA = new SimulatedCraftingSandboxFactory();
        Sha256Digest logicDigest = storeA.RegisterLogicComponent(v1Bytes);
        Sha256Digest dataDigest = storeA.RegisterStaticData(bonusPack);

        using var seqA = new QueueSequencer(storeA, sandboxA);
        seqA.ProcessQueue([
            new(0, 0, new InitSessionCommand("snap-eq", 99UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(logicDigest)),
            new(2, 50, new LoadStaticDataCommand("economy", new SemVer(1, 0, 0), dataDigest, DataLoadMode.ReplaceAll)),
            new(3, 100, new DomainQueueCommand("p1", "start-work", StructuredValue.Empty)),
            new(4, 5000, new DomainQueueCommand("p1", "query-gold", StructuredValue.Empty)),
        ]);

        Sha256Digest uninterruptedStateHash = sandboxA.LastInstance!.ComputeStateHash();

        // Run B: snapshot at tick 500 (between event 350 and event 1100!), then restore into fresh sequencer
        var storeB = new ContentAddressedArtifactStore();
        storeB.RegisterLogicComponent(v1Bytes);
        storeB.RegisterStaticData(bonusPack);
        var sandboxB1 = new SimulatedCraftingSandboxFactory();

        Sha256Digest snapshotDigest;
        using (var seqB1 = new QueueSequencer(storeB, sandboxB1))
        {
            IReadOnlyList<ResponseEnvelope> part1 = seqB1.ProcessQueue([
                new(0, 0, new InitSessionCommand("snap-eq", 99UL, ExecutionProfile.Default, StructuredValue.Empty)),
                new(1, 0, new LoadLogicCommand(logicDigest)),
                new(2, 50, new LoadStaticDataCommand("economy", new SemVer(1, 0, 0), dataDigest, DataLoadMode.ReplaceAll)),
                new(3, 100, new DomainQueueCommand("p1", "start-work", StructuredValue.Empty)),
                new(4, 500, new CreateSnapshotCommand()),
            ]);

            var snapAck = Assert.IsType<ControlAckPayload>(part1[4].Payload);
            snapshotDigest = snapAck.SnapshotDigest!.Value;
            // Event at 350 fired before snapshot at 500; event at 1100 is still 600 ticks away!
            Assert.Equal(1100UL, part1[4].NextEventTick);
        }

        var sandboxB2 = new SimulatedCraftingSandboxFactory();
        using var seqB2 = new QueueSequencer(storeB, sandboxB2);
        IReadOnlyList<ResponseEnvelope> part2 = seqB2.ProcessQueue([
            new(5, 500, new RestoreSnapshotCommand(snapshotDigest)),
            new(6, 5000, new DomainQueueCommand("p1", "query-gold", StructuredValue.Empty)),
        ]);

        Assert.Equal(OutcomeStatus.Applied, part2[0].Status);
        Assert.Equal(1100UL, part2[0].NextEventTick);
        Assert.Equal(OutcomeStatus.Applied, part2[1].Status);
        // Only the remaining event at 1100 fired after restore!
        Assert.Equal([1100UL], sandboxB2.LastInstance!.StepCallTicks);
        Assert.Equal(uninterruptedStateHash, sandboxB2.LastInstance.ComputeStateHash());
    }

    [Fact]
    public void UpgradeLogic_MigratesStateAndStaticData_AndRollsBackOnFailure()
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        var sandbox = new SimulatedCraftingSandboxFactory();
        Sha256Digest v1Digest = store.RegisterLogicComponent("sim-v1"u8.ToArray(), markTrusted: true);
        Sha256Digest v2Digest = store.RegisterLogicComponent("sim-v2"u8.ToArray(), markTrusted: true);
        Sha256Digest untrustedDigest = store.RegisterLogicComponent("sim-hacked"u8.ToArray(), markTrusted: false);
        Sha256Digest bonusData = store.RegisterStaticData(StructuredValue.FromScalar(ScalarValue.S64(10)), markTrusted: true);

        using var sequencer = new QueueSequencer(store, sandbox);

        IReadOnlyList<ResponseEnvelope> beforeUpgrade = sequencer.ProcessQueue([
            new(0, 0, new InitSessionCommand("gaas-01", 1UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(v1Digest)),
            new(2, 10, new LoadStaticDataCommand("economy", new SemVer(1, 0, 0), bonusData, DataLoadMode.ReplaceAll)),
            new(3, 20, new DomainQueueCommand("p1", "start-craft-only", StructuredValue.Empty)),
            // Attempt untrusted upgrade -> fails policy, rolls back cleanly keeping v1 active!
            new(4, 50, new UpgradeLogicCommand(untrustedDigest, StructuredValue.Empty)),
        ]);

        Assert.Equal(OutcomeStatus.LifecycleFault, beforeUpgrade[4].Status);
        Assert.Equal(SequencerState.Active, sequencer.State);
        Assert.Equal(new SemVer(1, 0, 0), sequencer.ActiveComponentDescriptor!.LogicVersion);

        IReadOnlyList<ResponseEnvelope> afterUpgrade = sequencer.ProcessQueue([
            // Legitimate upgrade to v2 at tick 2000 (after craft at 1020 finishes!) -> doubles gold during migration!
            new(5, 2000, new UpgradeLogicCommand(v2Digest, StructuredValue.Empty)),
            new(6, 2000, new DomainQueueCommand("p1", "query-gold", StructuredValue.Empty)),
        ]);

        Assert.Equal(OutcomeStatus.Applied, afterUpgrade[0].Status);
        Assert.Equal(new SemVer(2, 0, 0), sequencer.ActiveComponentDescriptor!.LogicVersion);

        var query = Assert.IsType<DomainAppliedPayload>(afterUpgrade[1].Payload);
        // (100 base craft + 10 economy static bonus) * 2 migration multiplier = 220!
        Assert.Equal(220L, query.Response.Nodes[0].AsScalar().AsS64());
    }

    [Fact]
    public void ZeroTickCascadeLimit_FaultsDeterministicallyOnInfiniteZeroDelta()
    {
        var store = new ContentAddressedArtifactStore();
        var sandbox = new SimulatedCraftingSandboxFactory();
        Sha256Digest v1Digest = store.RegisterLogicComponent("sim-v1"u8.ToArray());

        var profile = ExecutionProfile.Default with { MaxZeroTickCascades = 5 };
        using var sequencer = new QueueSequencer(store, sandbox);

        IReadOnlyList<ResponseEnvelope> res = sequencer.ProcessQueue([
            new(0, 0, new InitSessionCommand("loop-01", 1UL, profile, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(v1Digest)),
            new(2, 10, new DomainQueueCommand("p1", "infinite-zero-cascade", StructuredValue.Empty)),
            new(3, 10, new AdvanceClockCommand()),
        ]);

        Assert.Equal(OutcomeStatus.LifecycleFault, res[3].Status);
        var fault = Assert.IsType<LifecycleFaultPayload>(res[3].Payload);
        Assert.Equal("ZeroTickCascadeLimitExceeded", fault.Failure.Code);
        Assert.Equal(SequencerState.Faulted, sequencer.State);
    }

    private sealed class SimulatedCraftingSandboxFactory : IGameComponentSandboxFactory
    {
        public SimulatedCraftingInstance? LastInstance { get; private set; }

        public GuestResult<IGameComponentInstance, LifecycleFailure> CreateInstance(
            ReadOnlySpan<byte> componentBytes,
            ExecutionProfile profile)
        {
            string tag = System.Text.Encoding.UTF8.GetString(componentBytes);
            SemVer version = tag == "sim-v2" ? new SemVer(2, 0, 0) : new SemVer(1, 0, 0);
            LastInstance = new SimulatedCraftingInstance(version);
            return GuestResult<IGameComponentInstance, LifecycleFailure>.Ok(LastInstance);
        }
    }

    private sealed class SimulatedCraftingInstance(SemVer version) : IGameComponentInstance
    {
        private readonly SortedDictionary<ulong, List<string>> _timers = [];
        private long _gold;
        private long _economyBonus;
        private bool _infiniteZeroCascade;

        public List<ulong> StepCallTicks { get; } = [];

        public ComponentDescriptor Describe() => new("crafting-rpg", version, new SemVer(1, 0, 0));

        public GuestResult<EventSchedule, LifecycleFailure> InitSession(SessionInit config) =>
            GuestResult<EventSchedule, LifecycleFailure>.Ok(EventSchedule.NoneScheduled);

        public GuestResult<EventSchedule, LifecycleFailure> ApplyStaticData(LogicalClock clock, StaticDataPack pack)
        {
            if (pack.Namespace == "economy" && !pack.Payload.IsEmpty)
            {
                _economyBonus = pack.Payload.Nodes[0].AsScalar().AsS64();
            }
            return GuestResult<EventSchedule, LifecycleFailure>.Ok(ComputeScheduleFrom(clock.Tick));
        }

        public GuestResult<EventSchedule, LifecycleFailure> RemoveStaticData(LogicalClock clock, string @namespace)
        {
            if (@namespace == "economy") _economyBonus = 0;
            return GuestResult<EventSchedule, LifecycleFailure>.Ok(ComputeScheduleFrom(clock.Tick));
        }

        public GuestResult<TickOutcome, LifecycleFailure> StepNextEvent(ulong tick)
        {
            StepCallTicks.Add(tick);

            if (_infiniteZeroCascade)
            {
                return GuestResult<TickOutcome, LifecycleFailure>.Ok(
                    new TickOutcome([new DomainEvent("cascade", StructuredValue.Empty)], EventSchedule.AfterTicks(0)));
            }

            var emitted = new List<DomainEvent>();
            if (_timers.Remove(tick, out List<string>? due))
            {
                foreach (string kind in due)
                {
                    if (kind == "buff.expired")
                    {
                        _gold += 50;
                    }
                    else if (kind == "craft.completed")
                    {
                        _gold += 100 + _economyBonus;
                    }
                    emitted.Add(new DomainEvent(kind, StructuredValue.FromScalar(ScalarValue.S64(_gold))));
                }
            }

            return GuestResult<TickOutcome, LifecycleFailure>.Ok(new TickOutcome(emitted, ComputeScheduleFrom(tick)));
        }

        public GuestResult<CommandOutcome, DomainRejection> ApplyCommand(DomainCommand command)
        {
            ulong now = command.Clock.Tick;
            switch (command.CommandKind)
            {
                case "start-work":
                    ScheduleTimer(now + 250, "buff.expired");
                    ScheduleTimer(now + 1000, "craft.completed");
                    return GuestResult<CommandOutcome, DomainRejection>.Ok(
                        new CommandOutcome(StructuredValue.Empty, [], ComputeScheduleFrom(now)));

                case "start-craft-only":
                    ScheduleTimer(now + 1000, "craft.completed");
                    return GuestResult<CommandOutcome, DomainRejection>.Ok(
                        new CommandOutcome(StructuredValue.Empty, [], ComputeScheduleFrom(now)));

                case "spend-gold":
                {
                    long cost = command.Payload.Nodes[0].AsScalar().AsS64();
                    if (_gold < cost)
                    {
                        return GuestResult<CommandOutcome, DomainRejection>.Err(
                            new DomainRejection("InsufficientGold", "Not enough gold.", StructuredValue.Empty));
                    }
                    _gold -= cost;
                    return GuestResult<CommandOutcome, DomainRejection>.Ok(
                        new CommandOutcome(StructuredValue.FromScalar(ScalarValue.S64(_gold)), [], ComputeScheduleFrom(now)));
                }

                case "query-gold":
                    return GuestResult<CommandOutcome, DomainRejection>.Ok(
                        new CommandOutcome(StructuredValue.FromScalar(ScalarValue.S64(_gold)), [], ComputeScheduleFrom(now)));

                case "infinite-zero-cascade":
                    _infiniteZeroCascade = true;
                    return GuestResult<CommandOutcome, DomainRejection>.Ok(
                        new CommandOutcome(StructuredValue.Empty, [], EventSchedule.AfterTicks(0)));

                default:
                    return GuestResult<CommandOutcome, DomainRejection>.Err(
                        new DomainRejection("UnknownCommand", command.CommandKind, StructuredValue.Empty));
            }
        }

        public Sha256Digest ComputeStateHash()
        {
            var writer = new DeterministicBinaryWriter();
            writer.WriteSemVer(version);
            writer.WriteS64(_gold);
            writer.WriteS64(_economyBonus);
            writer.WriteU32((uint)_timers.Count);
            foreach ((ulong t, List<string> evs) in _timers)
            {
                writer.WriteU64(t);
                writer.WriteU32((uint)evs.Count);
                foreach (string e in evs) writer.WriteString(e);
            }
            return Sha256Digest.Compute(writer.WrittenSpan);
        }

        public GuestResult<GuestStateSnapshot, LifecycleFailure> ExportState(ulong tick)
        {
            var timerNodes = new List<StructuredValueBuilder.ValueTree>();
            foreach ((ulong t, List<string> evs) in _timers)
            {
                foreach (string e in evs)
                {
                    timerNodes.Add(StructuredValueBuilder.Map(
                        ("tick", StructuredValueBuilder.U64(t)),
                        ("kind", StructuredValueBuilder.Str(e))));
                }
            }

            StructuredValue stateTree = StructuredValueBuilder.Map(
                ("gold", StructuredValueBuilder.S64(_gold)),
                ("timers", StructuredValueBuilder.Sequence([.. timerNodes]))).Build();

            return GuestResult<GuestStateSnapshot, LifecycleFailure>.Ok(
                new GuestStateSnapshot(
                    new SemVer(1, 0, 0),
                    tick,
                    ComputeScheduleFrom(tick),
                    ComputeStateHash(),
                    stateTree,
                    ReadOnlyMemory<byte>.Empty));
        }

        public GuestResult<EventSchedule, LifecycleFailure> ImportState(GuestStateSnapshot snapshot)
        {
            RestoreFromStructuredState(snapshot.StructuredState);
            return GuestResult<EventSchedule, LifecycleFailure>.Ok(ComputeScheduleFrom(snapshot.Tick));
        }

        public GuestResult<EventSchedule, LifecycleFailure> MigrateState(
            LogicalClock clock,
            SemVer fromLogicVersion,
            GuestStateSnapshot priorState,
            StructuredValue migrationParams)
        {
            RestoreFromStructuredState(priorState.StructuredState);
            if (fromLogicVersion.Major == 1 && version.Major == 2)
            {
                _gold *= 2;
            }
            return GuestResult<EventSchedule, LifecycleFailure>.Ok(ComputeScheduleFrom(clock.Tick));
        }

        private void RestoreFromStructuredState(StructuredValue stateTree)
        {
            _timers.Clear();
            foreach (FieldEntry entry in stateTree.Nodes[0].AsMapping())
            {
                if (entry.Key == "gold")
                {
                    _gold = stateTree.Nodes[(int)entry.NodeIndex].AsScalar().AsS64();
                }
                else if (entry.Key == "timers")
                {
                    foreach (uint itemIdx in stateTree.Nodes[(int)entry.NodeIndex].AsSequence())
                    {
                        ulong t = 0;
                        string k = string.Empty;
                        foreach (FieldEntry f in stateTree.Nodes[(int)itemIdx].AsMapping())
                        {
                            if (f.Key == "tick") t = stateTree.Nodes[(int)f.NodeIndex].AsScalar().AsU64();
                            if (f.Key == "kind") k = stateTree.Nodes[(int)f.NodeIndex].AsScalar().AsStr();
                        }
                        ScheduleTimer(t, k);
                    }
                }
            }
        }

        private void ScheduleTimer(ulong tick, string kind)
        {
            if (!_timers.TryGetValue(tick, out List<string>? list))
            {
                list = [];
                _timers[tick] = list;
            }
            list.Add(kind);
        }

        private EventSchedule ComputeScheduleFrom(ulong currentTick)
        {
            foreach (ulong scheduledTick in _timers.Keys)
            {
                return EventSchedule.AfterTicks(scheduledTick - currentTick);
            }
            return EventSchedule.NoneScheduled;
        }

        public void Dispose() { }
    }
}
