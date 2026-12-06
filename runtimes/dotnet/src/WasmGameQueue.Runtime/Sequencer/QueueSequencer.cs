using System.Diagnostics.CodeAnalysis;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sandbox;

namespace WasmGameQueue.Runtime.Sequencer;

/// <summary>
/// Lifecycle states of a <see cref="QueueSequencer"/> instance per <c>docs/architecture.md</c> §5.1.
/// </summary>
public enum SequencerState : byte
{
    Unbound = 0,
    Bootstrap = 1,
    Active = 2,
    Faulted = 3,
}

/// <summary>
/// Options controlling state-hash emission and rollback policies on a <see cref="QueueSequencer"/>.
/// </summary>
public sealed record QueueSequencerOptions
{
    /// <summary>Emit <c>post_state_digest</c> on every <c>DomainApplied</c> response for forensic trace/debug.</summary>
    public bool EmitStateHashEveryCommand { get; init; }

    /// <summary>
    /// When <see langword="true"/> (default), a <c>LifecycleFailure</c> or trap inside the candidate
    /// component during <c>UpgradeLogic</c> discards the candidate and preserves the active logic instance.
    /// </summary>
    public bool AtomicUpgradeRollback { get; init; } = true;

    public static QueueSequencerOptions Default { get; } = new();
}

/// <summary>
/// Deterministic command queue runner and Next-Event Horizon Scheduler (<c>docs/architecture.md</c> §3.1 &amp; §5).
/// </summary>
public sealed class QueueSequencer : IDisposable
{
    private readonly IArtifactStore _artifactStore;
    private readonly IGameComponentSandboxFactory _sandboxFactory;
    private readonly QueueSequencerOptions _options;
    private readonly SortedDictionary<string, List<StaticDataBindingEntry>> _staticDataByNamespace =
        new(Comparer<string>.Create(StructuredValue.CompareUtf8Keys));

    private IGameComponentInstance? _activeInstance;
    private bool _disposed;

    public SequencerState State { get; private set; } = SequencerState.Unbound;
    public string? SessionId { get; private set; }
    public ulong InitialSeed { get; private set; }
    public StructuredValue GenesisParams { get; private set; } = StructuredValue.Empty;
    public ExecutionProfile ExecutionProfile { get; private set; } = ExecutionProfile.Default;
    public ulong ExpectedSequence { get; private set; }
    public ulong CurrentTick { get; private set; }
    public ulong? NextEventTick { get; private set; }
    public Sha256Digest RollingTranscriptDigest { get; private set; } = Sha256Digest.Zero;
    public Sha256Digest? ActiveLogicDigest { get; private set; }
    public ComponentDescriptor? ActiveComponentDescriptor { get; private set; }

    public QueueSequencer(
        IArtifactStore artifactStore,
        IGameComponentSandboxFactory sandboxFactory,
        QueueSequencerOptions? options = null)
    {
        ArgumentNullException.ThrowIfNull(artifactStore);
        ArgumentNullException.ThrowIfNull(sandboxFactory);
        _artifactStore = artifactStore;
        _sandboxFactory = sandboxFactory;
        _options = options ?? QueueSequencerOptions.Default;
    }

    /// <summary>
    /// Computes the guest's current state digest without processing a command (<c>null</c> unless Active).
    /// Clients use it for the claimed state digest of a <see cref="SegmentUpload"/>.
    /// </summary>
    public Sha256Digest? ComputeCurrentStateDigest()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        if (State != SequencerState.Active)
        {
            return null;
        }
        try
        {
            return _activeInstance!.ComputeStateHash();
        }
        catch (ComponentTrapException)
        {
            State = SequencerState.Faulted;
            DisposeActiveInstance();
            return null;
        }
    }

    /// <summary>
    /// Captures the session as a <c>WGQS</c> snapshot without processing a command, so the rolling
    /// transcript is untouched. <see cref="SnapshotEnvelope.Sequence"/> is the next expected command
    /// sequence and the transcript covers every command before it. Validation servers store these
    /// checkpoints and resume later segments from them with <see cref="TryResumeFromSnapshot"/>.
    /// </summary>
    public bool TryCaptureSnapshot(
        [NotNullWhen(true)] out SnapshotEnvelope? snapshot,
        [NotNullWhen(false)] out LifecycleFailure? failure)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        snapshot = null;
        if (State != SequencerState.Active)
        {
            failure = new LifecycleFailure("InvalidLifecycleState", $"TryCaptureSnapshot requires Active state, found {State}.");
            return false;
        }

        GuestResult<GuestStateSnapshot, LifecycleFailure> exportRes;
        try
        {
            exportRes = _activeInstance!.ExportState(CurrentTick);
        }
        catch (ComponentTrapException trap)
        {
            State = SequencerState.Faulted;
            DisposeActiveInstance();
            failure = new LifecycleFailure("GuestTrapped", trap.Message);
            return false;
        }
        if (!exportRes.IsOk)
        {
            failure = exportRes.ErrValue!;
            return false;
        }

        GuestStateSnapshot guestSnap = exportRes.OkValue;
        if (!guestSnap.Schedule.TryResolveTargetTick(CurrentTick, out ulong? exportedNextTick) ||
            exportedNextTick != NextEventTick)
        {
            failure = new LifecycleFailure("SnapshotScheduleMismatch", "Exported snapshot schedule did not match active NextEventTick.");
            return false;
        }

        IReadOnlyList<StaticDataBindingEntry> manifest = GetCompactedStaticDataManifest();
        Sha256Digest digest = CanonicalHasher.ComputeSnapshotDigest(
            SessionId!,
            ExpectedSequence,
            CurrentTick,
            NextEventTick,
            ExecutionProfile,
            RollingTranscriptDigest,
            ActiveLogicDigest!.Value,
            ActiveComponentDescriptor!.LogicVersion,
            manifest,
            guestSnap);
        snapshot = new SnapshotEnvelope(
            SessionId!,
            ExpectedSequence,
            CurrentTick,
            NextEventTick,
            ExecutionProfile,
            RollingTranscriptDigest,
            ActiveLogicDigest.Value,
            ActiveComponentDescriptor.LogicVersion,
            manifest,
            guestSnap,
            digest);
        failure = null;
        return true;
    }

    /// <summary>
    /// Resumes an Unbound sequencer from a checkpoint made by <see cref="TryCaptureSnapshot"/> without
    /// processing a command: the next expected sequence, tick and rolling transcript continue exactly
    /// where the checkpoint left off.
    /// </summary>
    public bool TryResumeFromSnapshot(
        SnapshotEnvelope snapshot,
        out Sha256Digest stateDigest,
        [NotNullWhen(false)] out LifecycleFailure? failure)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        ArgumentNullException.ThrowIfNull(snapshot);
        stateDigest = default;
        if (State != SequencerState.Unbound)
        {
            failure = new LifecycleFailure("InvalidLifecycleState", $"TryResumeFromSnapshot requires Unbound state, found {State}.");
            return false;
        }

        Sha256Digest recomputed = CanonicalHasher.ComputeSnapshotDigest(
            snapshot.SessionId,
            snapshot.Sequence,
            snapshot.LogicalTick,
            snapshot.NextEventTick,
            snapshot.ExecutionProfile,
            snapshot.RollingTranscriptDigest,
            snapshot.LogicDigest,
            snapshot.LogicVersion,
            snapshot.StaticDataManifest,
            snapshot.GuestSnapshot);
        if (recomputed != snapshot.SnapshotDigest)
        {
            failure = new LifecycleFailure("SnapshotDigestMismatch", $"Snapshot header digest {snapshot.SnapshotDigest}, computed {recomputed}.");
            return false;
        }

        IGameComponentInstance? instance;
        ComponentDescriptor? descriptor;
        try
        {
            if (!TryInstantiateFromSnapshot(snapshot, out instance, out descriptor, out stateDigest, out failure))
            {
                _staticDataByNamespace.Clear();
                return false;
            }
        }
        catch (ComponentTrapException trap)
        {
            _staticDataByNamespace.Clear();
            failure = new LifecycleFailure("GuestTrapped", trap.Message);
            return false;
        }

        _activeInstance = instance;
        SessionId = snapshot.SessionId;
        ExecutionProfile = snapshot.ExecutionProfile;
        ActiveLogicDigest = snapshot.LogicDigest;
        ActiveComponentDescriptor = descriptor;
        CurrentTick = snapshot.LogicalTick;
        NextEventTick = snapshot.NextEventTick;
        RollingTranscriptDigest = snapshot.RollingTranscriptDigest;
        ExpectedSequence = snapshot.Sequence;
        State = SequencerState.Active;
        return true;
    }

    public IReadOnlyList<StaticDataBindingEntry> GetCompactedStaticDataManifest()
    {
        var result = new List<StaticDataBindingEntry>();
        foreach (List<StaticDataBindingEntry> chain in _staticDataByNamespace.Values)
        {
            result.AddRange(chain);
        }
        return result;
    }

    /// <summary>
    /// Returns all static data namespaces currently bound in the active session, sorted canonically in UTF-8 order.
    /// Does not invoke guest WASM or mutate queue state.
    /// </summary>
    public IReadOnlyList<string> GetActiveStaticDataNamespaces() =>
        _staticDataByNamespace.Keys.ToArray();

    /// <summary>
    /// Returns <see langword="true"/> if <paramref name="namespace"/> currently has one or more active static data bindings.
    /// </summary>
    public bool HasStaticDataNamespace(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return _staticDataByNamespace.TryGetValue(@namespace, out List<StaticDataBindingEntry>? chain) && chain.Count > 0;
    }

    /// <summary>
    /// Returns the ordered active binding metadata chain (<c>ReplaceAll</c> base followed by any <c>Overlay</c> packs)
    /// for <paramref name="namespace"/>, or an empty list if unbound.
    /// </summary>
    public IReadOnlyList<StaticDataBindingEntry> GetStaticDataBindings(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        return _staticDataByNamespace.TryGetValue(@namespace, out List<StaticDataBindingEntry>? chain)
            ? chain.ToArray()
            : [];
    }

    /// <summary>
    /// Resolves the ordered active <see cref="StaticDataPack"/> chain (with full <see cref="StructuredValue"/> payloads)
    /// currently bound to <paramref name="namespace"/> from the configured <see cref="IArtifactStore"/>.
    /// Returns <see langword="false"/> if the namespace is unbound or any bound digest cannot be resolved.
    /// </summary>
    public bool TryGetStaticDataPacks(string @namespace, out IReadOnlyList<StaticDataPack> packs)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        if (!_staticDataByNamespace.TryGetValue(@namespace, out List<StaticDataBindingEntry>? chain) || chain.Count == 0)
        {
            packs = [];
            return false;
        }

        var resolved = new StaticDataPack[chain.Count];
        for (int i = 0; i < chain.Count; i++)
        {
            StaticDataBindingEntry entry = chain[i];
            if (!_artifactStore.TryResolveStaticData(entry.ContentDigest, out StructuredValue payload, out _))
            {
                packs = [];
                return false;
            }

            resolved[i] = new StaticDataPack(
                entry.Namespace,
                entry.SchemaVersion,
                entry.ContentDigest,
                entry.Mode,
                payload);
        }

        packs = resolved;
        return true;
    }

    /// <summary>
    /// Returns the ordered active <see cref="StaticDataPack"/> chain currently bound to <paramref name="namespace"/>,
    /// or an empty list if the namespace is unbound. Throws if a bound digest is missing from <see cref="IArtifactStore"/>.
    /// </summary>
    public IReadOnlyList<StaticDataPack> GetStaticDataPacks(string @namespace)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        if (!_staticDataByNamespace.TryGetValue(@namespace, out List<StaticDataBindingEntry>? chain) || chain.Count == 0)
        {
            return [];
        }

        var resolved = new StaticDataPack[chain.Count];
        for (int i = 0; i < chain.Count; i++)
        {
            StaticDataBindingEntry entry = chain[i];
            if (!_artifactStore.TryResolveStaticData(entry.ContentDigest, out StructuredValue payload, out LifecycleFailure? failure))
            {
                throw new InvalidOperationException(
                    $"Active static data binding '{entry.Namespace}' ({entry.ContentDigest}) could not be resolved: {failure?.Message}");
            }

            resolved[i] = new StaticDataPack(
                entry.Namespace,
                entry.SchemaVersion,
                entry.ContentDigest,
                entry.Mode,
                payload);
        }

        return resolved;
    }

    /// <summary>
    /// Resolves the most recently applied <see cref="StaticDataPack"/> for <paramref name="namespace"/>
    /// (the base <c>ReplaceAll</c> pack, or the latest <c>Overlay</c> pack if overlays have been applied).
    /// </summary>
    public bool TryGetLatestStaticData(string @namespace, out StaticDataPack? pack)
    {
        ArgumentNullException.ThrowIfNull(@namespace);
        if (!_staticDataByNamespace.TryGetValue(@namespace, out List<StaticDataBindingEntry>? chain) || chain.Count == 0)
        {
            pack = null;
            return false;
        }

        StaticDataBindingEntry latest = chain[^1];
        if (!_artifactStore.TryResolveStaticData(latest.ContentDigest, out StructuredValue payload, out _))
        {
            pack = null;
            return false;
        }

        pack = new StaticDataPack(
            latest.Namespace,
            latest.SchemaVersion,
            latest.ContentDigest,
            latest.Mode,
            payload);
        return true;
    }

    public IReadOnlyList<ResponseEnvelope> ProcessQueue(IEnumerable<CommandEnvelope> commands)
    {
        ArgumentNullException.ThrowIfNull(commands);
        var responses = new List<ResponseEnvelope>();
        foreach (CommandEnvelope cmd in commands)
        {
            responses.Add(ProcessCommand(cmd));
        }
        return responses;
    }

    public ResponseEnvelope ProcessCommand(CommandEnvelope envelope)
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        ArgumentNullException.ThrowIfNull(envelope);

        var scheduledSteps = new List<ScheduledEventStep>();

        if (State == SequencerState.Faulted)
        {
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.LifecycleFault,
                new LifecycleFaultPayload(
                    new LifecycleFailure("SessionFaulted", "Queue sequencer is in the Faulted state."),
                    CurrentTick),
                postStateDigest: null);
        }

        // Validate sequence continuity (RestoreSnapshot on an Unbound runner adopts snapshot.Sequence + 1 after restore,
        // or requires envelope.Sequence == snapshot.Sequence + 1).
        if (State != SequencerState.Unbound || envelope.Command is not RestoreSnapshotCommand)
        {
            if (envelope.Sequence != ExpectedSequence)
            {
                State = SequencerState.Faulted;
                return EmitResponse(
                    envelope,
                    scheduledSteps,
                    OutcomeStatus.LifecycleFault,
                    new LifecycleFaultPayload(
                        new LifecycleFailure(
                            "InvalidSequenceNumber",
                            $"Expected sequence {ExpectedSequence}, received {envelope.Sequence}."),
                        CurrentTick),
                    postStateDigest: null);
            }
        }

        if (State != SequencerState.Unbound && envelope.LogicalTick < CurrentTick)
        {
            State = SequencerState.Faulted;
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.LifecycleFault,
                new LifecycleFaultPayload(
                    new LifecycleFailure(
                        "ClockRegression",
                        $"Command tick {envelope.LogicalTick} regressed prior to current tick {CurrentTick}."),
                    CurrentTick),
                postStateDigest: null);
        }

        try
        {
            ValidateEnvelopeValues(envelope);
        }
        catch (StructuredValueValidationException ex)
        {
            State = SequencerState.Faulted;
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.LifecycleFault,
                new LifecycleFaultPayload(
                    new LifecycleFailure("InvalidStructuredValue", ex.Message),
                    CurrentTick),
                postStateDigest: null);
        }

        // In Active state, fast-forward all scheduled autonomous events up to and including envelope.LogicalTick
        // BEFORE executing the incoming command (Same-Tick Tie-Breaking Invariant, §5.2).
        if (State == SequencerState.Active)
        {
            if (!TryAdvanceHorizonToTick(
                    envelope.LogicalTick,
                    scheduledSteps,
                    out OutcomeStatus faultStatus,
                    out ResponsePayload? faultPayload))
            {
                State = SequencerState.Faulted;
                DisposeActiveInstance();
                return EmitResponse(envelope, scheduledSteps, faultStatus, faultPayload!, postStateDigest: null);
            }
        }

        return ExecuteDispatchedCommand(envelope, scheduledSteps);
    }

    private ResponseEnvelope ExecuteDispatchedCommand(
        CommandEnvelope envelope,
        List<ScheduledEventStep> scheduledSteps)
    {
        try
        {
            switch (envelope.Command)
            {
                case InitSessionCommand init:
                    return HandleInitSession(envelope, init, scheduledSteps);

                case LoadLogicCommand loadLogic:
                    return HandleLoadLogic(envelope, loadLogic, scheduledSteps);

                case LoadStaticDataCommand loadData:
                    return HandleLoadStaticData(envelope, loadData, scheduledSteps);

                case RemoveStaticDataCommand removeData:
                    return HandleRemoveStaticData(envelope, removeData, scheduledSteps);

                case DomainQueueCommand domainCmd:
                    return HandleDomainCommand(envelope, domainCmd, scheduledSteps);

                case AdvanceClockCommand:
                    return HandleAdvanceClock(envelope, scheduledSteps);

                case UpgradeLogicCommand upgrade:
                    return HandleUpgradeLogic(envelope, upgrade, scheduledSteps);

                case CreateSnapshotCommand:
                    return HandleCreateSnapshot(envelope, scheduledSteps);

                case RestoreSnapshotCommand restore:
                    return HandleRestoreSnapshot(envelope, restore, scheduledSteps);

                case AssertStateHashCommand assertHash:
                    return HandleAssertStateHash(envelope, assertHash, scheduledSteps);

                default:
                    return FaultLifecycle(
                        envelope,
                        scheduledSteps,
                        new LifecycleFailure("UnsupportedCommand", envelope.Command.GetType().Name));
            }
        }
        catch (ComponentTrapException trap)
        {
            State = SequencerState.Faulted;
            NextEventTick = null;
            DisposeActiveInstance();
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.TrapFault,
                new TrapFaultPayload(trap.TrapCode, CurrentTick),
                postStateDigest: null);
        }
    }

    private bool TryAdvanceHorizonToTick(
        ulong targetTick,
        List<ScheduledEventStep> scheduledSteps,
        out OutcomeStatus faultStatus,
        out ResponsePayload? faultPayload)
    {
        uint steppedEvents = 0;
        uint zeroTickChain = 0;

        while (NextEventTick is ulong evTick && evTick <= targetTick)
        {
            if (steppedEvents >= ExecutionProfile.MaxEventsPerAdvance)
            {
                faultStatus = OutcomeStatus.LifecycleFault;
                faultPayload = new LifecycleFaultPayload(
                    new LifecycleFailure(
                        "EventSpanLimitExceeded",
                        $"Exceeded MaxEventsPerAdvance ({ExecutionProfile.MaxEventsPerAdvance}) advancing toward tick {targetTick}."),
                    CurrentTick);
                return false;
            }

            CurrentTick = evTick;
            TickOutcome tickOutcome;
            try
            {
                GuestResult<TickOutcome, LifecycleFailure> stepRes = _activeInstance!.StepNextEvent(evTick);
                if (!stepRes.IsOk)
                {
                    faultStatus = OutcomeStatus.LifecycleFault;
                    faultPayload = new LifecycleFaultPayload(stepRes.ErrValue, evTick);
                    return false;
                }
                tickOutcome = stepRes.OkValue;
            }
            catch (ComponentTrapException trap)
            {
                faultStatus = OutcomeStatus.TrapFault;
                faultPayload = new TrapFaultPayload(trap.TrapCode, evTick);
                return false;
            }

            scheduledSteps.Add(new ScheduledEventStep(evTick, tickOutcome.Events));
            steppedEvents++;

            if (!tickOutcome.Schedule.IsScheduled)
            {
                NextEventTick = null;
                zeroTickChain = 0;
            }
            else if (tickOutcome.Schedule.DeltaTicks == 0)
            {
                zeroTickChain++;
                if (zeroTickChain > ExecutionProfile.MaxZeroTickCascades)
                {
                    faultStatus = OutcomeStatus.LifecycleFault;
                    faultPayload = new LifecycleFaultPayload(
                        new LifecycleFailure(
                            "ZeroTickCascadeLimitExceeded",
                            $"Exceeded MaxZeroTickCascades ({ExecutionProfile.MaxZeroTickCascades}) at tick {evTick}."),
                        evTick);
                    return false;
                }
                NextEventTick = evTick;
            }
            else
            {
                zeroTickChain = 0;
                if (!tickOutcome.Schedule.TryResolveTargetTick(evTick, out ulong? resolvedNext))
                {
                    faultStatus = OutcomeStatus.LifecycleFault;
                    faultPayload = new LifecycleFaultPayload(
                        new LifecycleFailure("ScheduleTickOverflow", $"Tick schedule overflow at tick {evTick}."),
                        evTick);
                    return false;
                }
                NextEventTick = resolvedNext;
            }
        }

        CurrentTick = targetTick;
        faultStatus = default;
        faultPayload = null;
        return true;
    }

    private ResponseEnvelope HandleInitSession(
        CommandEnvelope envelope,
        InitSessionCommand init,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Unbound)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"InitSession requires Unbound state, found {State}."));
        }

        SessionId = init.SessionId;
        InitialSeed = init.InitialSeed;
        ExecutionProfile = init.Profile;
        GenesisParams = init.Params;
        CurrentTick = envelope.LogicalTick;
        NextEventTick = null;
        State = SequencerState.Bootstrap;
        ExpectedSequence = envelope.Sequence + 1;

        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.InitSession),
            postStateDigest: null);
    }

    private ResponseEnvelope HandleLoadLogic(
        CommandEnvelope envelope,
        LoadLogicCommand loadLogic,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Bootstrap)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"LoadLogic requires Bootstrap state, found {State}."));
        }

        if (!_artifactStore.TryResolveLogicComponent(
                loadLogic.LogicDigest,
                out ReadOnlyMemory<byte> wasmBytes,
                out LifecycleFailure? resolveFailure))
        {
            return FaultLifecycle(envelope, scheduledSteps, resolveFailure!);
        }

        GuestResult<IGameComponentInstance, LifecycleFailure> created =
            _sandboxFactory.CreateInstance(wasmBytes.Span, ExecutionProfile);
        if (!created.IsOk)
        {
            return FaultLifecycle(envelope, scheduledSteps, created.ErrValue);
        }

        IGameComponentInstance instance = created.OkValue;
        try
        {
            ComponentDescriptor descriptor = instance.Describe();
            var sessionConfig = new SessionInit(
                SessionId!,
                InitialSeed,
                new LogicalClock(envelope.LogicalTick, envelope.Sequence),
                GenesisParams);

            GuestResult<EventSchedule, LifecycleFailure> initRes = instance.InitSession(sessionConfig);
            if (!initRes.IsOk)
            {
                instance.Dispose();
                return FaultLifecycle(envelope, scheduledSteps, initRes.ErrValue);
            }

            if (!TryApplySchedule(envelope.LogicalTick, initRes.OkValue, out LifecycleFailure? schedErr))
            {
                instance.Dispose();
                return FaultLifecycle(envelope, scheduledSteps, schedErr!);
            }

            Sha256Digest stateDigest = instance.ComputeStateHash();
            _activeInstance = instance;
            ActiveLogicDigest = loadLogic.LogicDigest;
            ActiveComponentDescriptor = descriptor;
            CurrentTick = envelope.LogicalTick;
            State = SequencerState.Active;
            ExpectedSequence = envelope.Sequence + 1;

            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.Applied,
                new ControlAckPayload(QueueCommandKind.LoadLogic, Component: descriptor),
                postStateDigest: stateDigest);
        }
        catch
        {
            instance.Dispose();
            throw;
        }
    }

    private ResponseEnvelope HandleLoadStaticData(
        CommandEnvelope envelope,
        LoadStaticDataCommand loadData,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"LoadStaticData requires Active state, found {State}."));
        }

        if (!_artifactStore.TryResolveStaticData(
                loadData.ContentDigest,
                out StructuredValue payload,
                out LifecycleFailure? resolveFailure))
        {
            return FaultLifecycle(envelope, scheduledSteps, resolveFailure!);
        }

        payload.ValidateCanonical(ExecutionProfile.MaxValueArenaNodes);

        var pack = new StaticDataPack(
            loadData.Namespace,
            loadData.SchemaVersion,
            loadData.ContentDigest,
            loadData.Mode,
            payload);
        var clock = new LogicalClock(envelope.LogicalTick, envelope.Sequence);

        GuestResult<EventSchedule, LifecycleFailure> res = _activeInstance!.ApplyStaticData(clock, pack);
        if (!res.IsOk)
        {
            return FaultLifecycle(envelope, scheduledSteps, res.ErrValue);
        }

        if (!TryApplySchedule(envelope.LogicalTick, res.OkValue, out LifecycleFailure? schedErr))
        {
            return FaultLifecycle(envelope, scheduledSteps, schedErr!);
        }

        RecordStaticDataBinding(new StaticDataBindingEntry(
            loadData.Namespace,
            loadData.SchemaVersion,
            loadData.Mode,
            loadData.ContentDigest));

        ExpectedSequence = envelope.Sequence + 1;
        Sha256Digest? postDigest = _options.EmitStateHashEveryCommand ? _activeInstance.ComputeStateHash() : null;

        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.LoadStaticData),
            postDigest);
    }

    private ResponseEnvelope HandleRemoveStaticData(
        CommandEnvelope envelope,
        RemoveStaticDataCommand removeData,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"RemoveStaticData requires Active state, found {State}."));
        }

        var clock = new LogicalClock(envelope.LogicalTick, envelope.Sequence);
        GuestResult<EventSchedule, LifecycleFailure> res = _activeInstance!.RemoveStaticData(clock, removeData.Namespace);
        if (!res.IsOk)
        {
            return FaultLifecycle(envelope, scheduledSteps, res.ErrValue);
        }

        if (!TryApplySchedule(envelope.LogicalTick, res.OkValue, out LifecycleFailure? schedErr))
        {
            return FaultLifecycle(envelope, scheduledSteps, schedErr!);
        }

        _staticDataByNamespace.Remove(removeData.Namespace);
        ExpectedSequence = envelope.Sequence + 1;
        Sha256Digest? postDigest = _options.EmitStateHashEveryCommand ? _activeInstance.ComputeStateHash() : null;

        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.RemoveStaticData),
            postDigest);
    }

    private ResponseEnvelope HandleDomainCommand(
        CommandEnvelope envelope,
        DomainQueueCommand domainCmd,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"DomainCommand requires Active state, found {State}."));
        }

        var guestCmd = new DomainCommand(
            new LogicalClock(envelope.LogicalTick, envelope.Sequence),
            domainCmd.ActorId,
            domainCmd.CommandKind,
            domainCmd.Payload);

        GuestResult<CommandOutcome, DomainRejection> res = _activeInstance!.ApplyCommand(guestCmd);
        ExpectedSequence = envelope.Sequence + 1;

        if (!res.IsOk)
        {
            // DomainRejection leaves logical state and NextEventTick untouched.
            Sha256Digest? rejDigest = _options.EmitStateHashEveryCommand ? _activeInstance.ComputeStateHash() : null;
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.DomainRejected,
                new DomainRejectedPayload(res.ErrValue),
                rejDigest);
        }

        CommandOutcome outcome = res.OkValue;
        if (!TryApplySchedule(envelope.LogicalTick, outcome.Schedule, out LifecycleFailure? schedErr))
        {
            return FaultLifecycle(envelope, scheduledSteps, schedErr!);
        }

        Sha256Digest? postDigest = _options.EmitStateHashEveryCommand ? _activeInstance.ComputeStateHash() : null;
        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new DomainAppliedPayload(outcome.Response, outcome.Events),
            postDigest);
    }

    private ResponseEnvelope HandleAdvanceClock(
        CommandEnvelope envelope,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"AdvanceClock requires Active state, found {State}."));
        }

        // Pre-command horizon loop has already stepped all events <= envelope.LogicalTick and set CurrentTick.
        ExpectedSequence = envelope.Sequence + 1;
        Sha256Digest? postDigest = _options.EmitStateHashEveryCommand ? _activeInstance!.ComputeStateHash() : null;

        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.AdvanceClock),
            postDigest);
    }

    private ResponseEnvelope HandleUpgradeLogic(
        CommandEnvelope envelope,
        UpgradeLogicCommand upgrade,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"UpgradeLogic requires Active state, found {State}."));
        }

        if (!_artifactStore.TryResolveLogicComponent(
                upgrade.TargetLogicDigest,
                out ReadOnlyMemory<byte> targetWasm,
                out LifecycleFailure? resolveFailure))
        {
            return HandleUpgradeFailure(envelope, scheduledSteps, resolveFailure!);
        }

        // Step 1: Export state from active instance at envelope.LogicalTick.
        GuestResult<GuestStateSnapshot, LifecycleFailure> exportRes = _activeInstance!.ExportState(envelope.LogicalTick);
        if (!exportRes.IsOk)
        {
            return FaultLifecycle(envelope, scheduledSteps, exportRes.ErrValue);
        }

        // Step 2: Instantiate candidate new component in isolated memory.
        GuestResult<IGameComponentInstance, LifecycleFailure> created =
            _sandboxFactory.CreateInstance(targetWasm.Span, ExecutionProfile);
        if (!created.IsOk)
        {
            return HandleUpgradeFailure(envelope, scheduledSteps, created.ErrValue);
        }

        IGameComponentInstance candidate = created.OkValue;
        var clock = new LogicalClock(envelope.LogicalTick, envelope.Sequence);

        try
        {
            ComponentDescriptor newDescriptor = candidate.Describe();

            // Step 3: Replay compacted StaticDataManifest in canonical order.
            foreach (StaticDataBindingEntry binding in GetCompactedStaticDataManifest())
            {
                if (!_artifactStore.TryResolveStaticData(
                        binding.ContentDigest,
                        out StructuredValue staticPayload,
                        out LifecycleFailure? dataErr))
                {
                    candidate.Dispose();
                    return HandleUpgradeFailure(envelope, scheduledSteps, dataErr!);
                }

                var pack = new StaticDataPack(
                    binding.Namespace,
                    binding.SchemaVersion,
                    binding.ContentDigest,
                    binding.Mode,
                    staticPayload);

                GuestResult<EventSchedule, LifecycleFailure> dataRes = candidate.ApplyStaticData(clock, pack);
                if (!dataRes.IsOk)
                {
                    candidate.Dispose();
                    return HandleUpgradeFailure(envelope, scheduledSteps, dataRes.ErrValue);
                }
            }

            // Step 4: Migrate state from old version into candidate.
            GuestResult<EventSchedule, LifecycleFailure> migrateRes = candidate.MigrateState(
                clock,
                ActiveComponentDescriptor!.LogicVersion,
                exportRes.OkValue,
                upgrade.MigrationParams);

            if (!migrateRes.IsOk)
            {
                candidate.Dispose();
                return HandleUpgradeFailure(envelope, scheduledSteps, migrateRes.ErrValue);
            }

            if (!migrateRes.OkValue.TryResolveTargetTick(envelope.LogicalTick, out ulong? newNextEventTick))
            {
                candidate.Dispose();
                return HandleUpgradeFailure(
                    envelope,
                    scheduledSteps,
                    new LifecycleFailure("ScheduleTickOverflow", "Migrated schedule overflowed u64 tick range."));
            }

            Sha256Digest newStateDigest = candidate.ComputeStateHash();

            // Step 5: Atomic swap! Dispose old instance and promote candidate.
            _activeInstance.Dispose();
            _activeInstance = candidate;
            ActiveLogicDigest = upgrade.TargetLogicDigest;
            ActiveComponentDescriptor = newDescriptor;
            NextEventTick = newNextEventTick;
            ExpectedSequence = envelope.Sequence + 1;

            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.Applied,
                new ControlAckPayload(QueueCommandKind.UpgradeLogic, Component: newDescriptor),
                postStateDigest: newStateDigest);
        }
        catch (ComponentTrapException trap)
        {
            candidate.Dispose();
            if (_options.AtomicUpgradeRollback)
            {
                ExpectedSequence = envelope.Sequence + 1;
                return EmitResponse(
                    envelope,
                    scheduledSteps,
                    OutcomeStatus.TrapFault,
                    new TrapFaultPayload(trap.TrapCode, envelope.LogicalTick),
                    postStateDigest: _activeInstance.ComputeStateHash());
            }

            throw;
        }
    }

    private ResponseEnvelope HandleUpgradeFailure(
        CommandEnvelope envelope,
        List<ScheduledEventStep> scheduledSteps,
        LifecycleFailure failure)
    {
        if (_options.AtomicUpgradeRollback && _activeInstance is not null)
        {
            ExpectedSequence = envelope.Sequence + 1;
            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.LifecycleFault,
                new LifecycleFaultPayload(failure, envelope.LogicalTick),
                postStateDigest: _activeInstance.ComputeStateHash());
        }

        return FaultLifecycle(envelope, scheduledSteps, failure);
    }

    private ResponseEnvelope HandleCreateSnapshot(
        CommandEnvelope envelope,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"CreateSnapshot requires Active state, found {State}."));
        }

        GuestResult<GuestStateSnapshot, LifecycleFailure> exportRes = _activeInstance!.ExportState(envelope.LogicalTick);
        if (!exportRes.IsOk)
        {
            return FaultLifecycle(envelope, scheduledSteps, exportRes.ErrValue);
        }

        GuestStateSnapshot guestSnap = exportRes.OkValue;
        if (!guestSnap.Schedule.TryResolveTargetTick(envelope.LogicalTick, out ulong? exportedNextTick) ||
            exportedNextTick != NextEventTick)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure(
                    "SnapshotScheduleMismatch",
                    $"Exported snapshot schedule ({exportedNextTick?.ToString() ?? "none"}) did not match active NextEventTick ({NextEventTick?.ToString() ?? "none"})."));
        }

        IReadOnlyList<StaticDataBindingEntry> manifest = GetCompactedStaticDataManifest();

        Sha256Digest snapshotDigest = CanonicalHasher.ComputeSnapshotDigest(
            SessionId!,
            envelope.Sequence,
            envelope.LogicalTick,
            NextEventTick,
            ExecutionProfile,
            RollingTranscriptDigest,
            ActiveLogicDigest!.Value,
            ActiveComponentDescriptor!.LogicVersion,
            manifest,
            guestSnap);

        var snapshotEnvelope = new SnapshotEnvelope(
            SessionId!,
            envelope.Sequence,
            envelope.LogicalTick,
            NextEventTick,
            ExecutionProfile,
            RollingTranscriptDigest,
            ActiveLogicDigest.Value,
            ActiveComponentDescriptor.LogicVersion,
            manifest,
            guestSnap,
            snapshotDigest);

        _artifactStore.StoreSnapshot(snapshotEnvelope);
        ExpectedSequence = envelope.Sequence + 1;

        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.CreateSnapshot, SnapshotDigest: snapshotDigest),
            postStateDigest: guestSnap.StateDigest);
    }

    private ResponseEnvelope HandleRestoreSnapshot(
        CommandEnvelope envelope,
        RestoreSnapshotCommand restore,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Unbound)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"RestoreSnapshot requires Unbound state, found {State}."));
        }

        if (!_artifactStore.TryResolveSnapshot(
                restore.SnapshotDigest,
                out SnapshotEnvelope? snap,
                out LifecycleFailure? snapErr))
        {
            return FaultLifecycle(envelope, scheduledSteps, snapErr!);
        }

        if (envelope.LogicalTick < snap!.LogicalTick)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure(
                    "ClockRegression",
                    $"RestoreSnapshot tick {envelope.LogicalTick} precedes snapshot tick {snap.LogicalTick}."));
        }

        if (!TryInstantiateFromSnapshot(snap, out IGameComponentInstance? instance, out ComponentDescriptor? descriptor, out Sha256Digest restoredHash, out LifecycleFailure? restoreErr))
        {
            return FaultLifecycle(envelope, scheduledSteps, restoreErr!);
        }

        try
        {
            ulong? importedNextTick = snap.NextEventTick;
            _activeInstance = instance;
            SessionId = snap.SessionId;
            ExecutionProfile = snap.ExecutionProfile;
            ActiveLogicDigest = snap.LogicDigest;
            ActiveComponentDescriptor = descriptor;
            CurrentTick = snap.LogicalTick;
            NextEventTick = importedNextTick;
            RollingTranscriptDigest = snap.RollingTranscriptDigest;
            State = SequencerState.Active;
            ExpectedSequence = envelope.Sequence + 1;

            // If RestoreSnapshot itself is stamped at a tick > snap.LogicalTick, advance due events cleanly!
            if (envelope.LogicalTick > snap.LogicalTick)
            {
                if (!TryAdvanceHorizonToTick(
                        envelope.LogicalTick,
                        scheduledSteps,
                        out OutcomeStatus faultStatus,
                        out ResponsePayload? faultPayload))
                {
                    State = SequencerState.Faulted;
                    DisposeActiveInstance();
                    return EmitResponse(envelope, scheduledSteps, faultStatus, faultPayload!, postStateDigest: null);
                }
                restoredHash = _activeInstance.ComputeStateHash();
            }

            return EmitResponse(
                envelope,
                scheduledSteps,
                OutcomeStatus.Applied,
                new ControlAckPayload(QueueCommandKind.RestoreSnapshot, Component: descriptor, SnapshotDigest: restore.SnapshotDigest),
                postStateDigest: restoredHash);
        }
        catch
        {
            instance.Dispose();
            throw;
        }
    }

    /// <summary>
    /// Instantiates the snapshot's logic, rebinds its static data manifest and imports the guest state,
    /// checking the schedule and state digest against the snapshot header. Rebinds the static data
    /// namespaces; the caller commits the rest of the sequencer state. Guest traps propagate.
    /// </summary>
    private bool TryInstantiateFromSnapshot(
        SnapshotEnvelope snap,
        [NotNullWhen(true)] out IGameComponentInstance? instance,
        [NotNullWhen(true)] out ComponentDescriptor? descriptor,
        out Sha256Digest stateDigest,
        [NotNullWhen(false)] out LifecycleFailure? failure)
    {
        instance = null;
        descriptor = null;
        stateDigest = default;

        if (!_artifactStore.TryResolveLogicComponent(snap.LogicDigest, out ReadOnlyMemory<byte> wasmBytes, out LifecycleFailure? logicErr))
        {
            failure = logicErr!;
            return false;
        }

        GuestResult<IGameComponentInstance, LifecycleFailure> created =
            _sandboxFactory.CreateInstance(wasmBytes.Span, snap.ExecutionProfile);
        if (!created.IsOk)
        {
            failure = created.ErrValue;
            return false;
        }

        IGameComponentInstance candidate = created.OkValue;
        try
        {
            ComponentDescriptor described = candidate.Describe();
            var restoreClock = new LogicalClock(snap.LogicalTick, snap.Sequence);

            _staticDataByNamespace.Clear();
            foreach (StaticDataBindingEntry entry in snap.StaticDataManifest)
            {
                if (!_artifactStore.TryResolveStaticData(entry.ContentDigest, out StructuredValue dataPayload, out LifecycleFailure? dataErr))
                {
                    candidate.Dispose();
                    failure = dataErr!;
                    return false;
                }

                var pack = new StaticDataPack(entry.Namespace, entry.SchemaVersion, entry.ContentDigest, entry.Mode, dataPayload);
                GuestResult<EventSchedule, LifecycleFailure> applyRes = candidate.ApplyStaticData(restoreClock, pack);
                if (!applyRes.IsOk)
                {
                    candidate.Dispose();
                    failure = applyRes.ErrValue;
                    return false;
                }

                RecordStaticDataBinding(entry);
            }

            GuestResult<EventSchedule, LifecycleFailure> importRes = candidate.ImportState(snap.GuestSnapshot);
            if (!importRes.IsOk)
            {
                candidate.Dispose();
                failure = importRes.ErrValue;
                return false;
            }

            if (!importRes.OkValue.TryResolveTargetTick(snap.LogicalTick, out ulong? importedNextTick) ||
                importedNextTick != snap.NextEventTick)
            {
                candidate.Dispose();
                failure = new LifecycleFailure(
                    "SnapshotScheduleMismatch",
                    "Imported guest schedule did not match snapshot header NextEventTick.");
                return false;
            }

            Sha256Digest restoredHash = candidate.ComputeStateHash();
            if (restoredHash != snap.GuestSnapshot.StateDigest)
            {
                candidate.Dispose();
                failure = new LifecycleFailure(
                    "RestoredStateHashMismatch",
                    $"Expected state digest {snap.GuestSnapshot.StateDigest}, computed {restoredHash}.");
                return false;
            }

            instance = candidate;
            descriptor = described;
            stateDigest = restoredHash;
            failure = null;
            return true;
        }
        catch
        {
            candidate.Dispose();
            throw;
        }
    }

    private ResponseEnvelope HandleAssertStateHash(
        CommandEnvelope envelope,
        AssertStateHashCommand assertHash,
        List<ScheduledEventStep> scheduledSteps)
    {
        if (State != SequencerState.Active)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure("InvalidLifecycleState", $"AssertStateHash requires Active state, found {State}."));
        }

        Sha256Digest actual = _activeInstance!.ComputeStateHash();
        if (actual != assertHash.ExpectedStateDigest)
        {
            return FaultLifecycle(
                envelope,
                scheduledSteps,
                new LifecycleFailure(
                    "StateHashAssertionFailed",
                    $"Expected state hash {assertHash.ExpectedStateDigest}, actual {actual}."));
        }

        ExpectedSequence = envelope.Sequence + 1;
        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.Applied,
            new ControlAckPayload(QueueCommandKind.AssertStateHash),
            postStateDigest: actual);
    }

    private bool TryApplySchedule(ulong anchorTick, EventSchedule schedule, out LifecycleFailure? failure)
    {
        if (!schedule.TryResolveTargetTick(anchorTick, out ulong? nextTick))
        {
            failure = new LifecycleFailure("ScheduleTickOverflow", $"Event schedule overflowed u64 at tick {anchorTick}.");
            return false;
        }

        NextEventTick = nextTick;
        failure = null;
        return true;
    }

    private void RecordStaticDataBinding(StaticDataBindingEntry entry)
    {
        if (entry.Mode == DataLoadMode.ReplaceAll || !_staticDataByNamespace.TryGetValue(entry.Namespace, out List<StaticDataBindingEntry>? list))
        {
            _staticDataByNamespace[entry.Namespace] = [entry];
        }
        else
        {
            list.Add(entry);
        }
    }

    private void ValidateEnvelopeValues(CommandEnvelope envelope)
    {
        uint maxNodes = envelope.Command is InitSessionCommand init
            ? init.Profile.MaxValueArenaNodes
            : ExecutionProfile.MaxValueArenaNodes;

        switch (envelope.Command)
        {
            case InitSessionCommand initCmd:
                initCmd.Params.ValidateCanonical(maxNodes);
                break;
            case DomainQueueCommand domCmd:
                domCmd.Payload.ValidateCanonical(maxNodes);
                break;
            case UpgradeLogicCommand upgCmd:
                upgCmd.MigrationParams.ValidateCanonical(maxNodes);
                break;
        }
    }

    private ResponseEnvelope FaultLifecycle(
        CommandEnvelope envelope,
        List<ScheduledEventStep> scheduledSteps,
        LifecycleFailure failure)
    {
        State = SequencerState.Faulted;
        NextEventTick = null;
        DisposeActiveInstance();
        return EmitResponse(
            envelope,
            scheduledSteps,
            OutcomeStatus.LifecycleFault,
            new LifecycleFaultPayload(failure, CurrentTick),
            postStateDigest: null);
    }

    private ResponseEnvelope EmitResponse(
        CommandEnvelope commandEnvelope,
        IReadOnlyList<ScheduledEventStep> scheduledSteps,
        OutcomeStatus status,
        ResponsePayload payload,
        Sha256Digest? postStateDigest)
    {
        Sha256Digest cmdHash = CanonicalHasher.HashCommand(commandEnvelope);
        Sha256Digest rspBodyHash = CanonicalHasher.HashResponseBody(
            commandEnvelope.Sequence,
            commandEnvelope.LogicalTick,
            scheduledSteps,
            status,
            payload,
            NextEventTick,
            postStateDigest);

        RollingTranscriptDigest = CanonicalHasher.AdvanceTranscriptDigest(
            RollingTranscriptDigest,
            cmdHash,
            rspBodyHash);

        return new ResponseEnvelope(
            commandEnvelope.Sequence,
            commandEnvelope.LogicalTick,
            scheduledSteps,
            status,
            payload,
            NextEventTick,
            postStateDigest,
            RollingTranscriptDigest);
    }

    private void DisposeActiveInstance()
    {
        _activeInstance?.Dispose();
        _activeInstance = null;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        DisposeActiveInstance();
    }
}
