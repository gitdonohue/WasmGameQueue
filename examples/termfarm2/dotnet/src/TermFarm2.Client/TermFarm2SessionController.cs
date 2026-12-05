using System.Diagnostics;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sandbox;
using WasmGameQueue.Runtime.Sequencer;
using WasmGameQueue.Runtime.Wasmtime;

namespace TermFarm2.Client;

/// <summary>
/// Thin game-data-free session controller connecting any .NET front-end (WinUI 3 desktop or Termina CLI)
/// to <see cref="QueueSequencer"/> and the C#-built <see cref="TermFarm2Catalog"/> artifacts.
/// </summary>
public sealed class TermFarm2SessionController : IDisposable
{
    private readonly WasmtimeComponentSandboxFactory _serverSandboxFactory = new();
    private readonly IGameComponentSandboxFactory _liveSandboxFactory;
    private readonly List<CommandEnvelope> _recordedCommands = [];
    private readonly List<ResponseEnvelope> _recordedResponses = [];
    private readonly List<QueueActivityEntry> _activityLog = [];
    private readonly HashSet<string> _activeOverlayIds = new(StringComparer.Ordinal);
    private readonly Dictionary<Sha256Digest, BundledArtifact> _importedArtifacts = [];

    private ContentAddressedArtifactStore _artifactStore;
    private QueueSequencer _sequencer;

    /// <summary>
    /// Per-call fuel budget. The C# NativeAOT-LLVM guest initializes its managed runtime inside the
    /// first guest call, which needs far more fuel than a Rust guest. Matches the Rust termfarm2 client.
    /// </summary>
    public const ulong FuelPerCall = 200_000_000;

    public static ExecutionProfile GuestExecutionProfile { get; } = new() { FuelPerCall = FuelPerCall };

    public TermFarm2Catalog Catalog { get; }
    public FarmView CurrentFarm { get; private set; } = FarmView.Empty;
    public ulong DisplayTick { get; private set; }
    public int TotalAutonomousEventSteps { get; private set; }
    public Sha256Digest? LastSnapshotDigest { get; private set; }
    public SequencerState SequencerState => _sequencer.State;

    public IReadOnlyList<CommandEnvelope> RecordedCommands => _recordedCommands;
    public IReadOnlyList<ResponseEnvelope> RecordedResponses => _recordedResponses;
    public IReadOnlyList<QueueActivityEntry> ActivityLog => _activityLog;
    public IReadOnlySet<string> ActiveOverlayIds => _activeOverlayIds;

    public Sha256Digest LogicDigest => Catalog.LogicDigest;
    public ulong? NextEventTick => _sequencer.NextEventTick;
    public Sha256Digest RollingTranscriptDigest => _sequencer.RollingTranscriptDigest;
    public ComponentDescriptor? ComponentInfo => _sequencer.ActiveComponentDescriptor;

    public const string InProcessGuestAssemblyFileName = "TermFarm2.Logic.InProcess.dll";
    public const string InProcessGuestInstanceTypeName = "WasmGameQueue.Guest.InProcess.InProcessGuestInstance";

    /// <summary>
    /// <see langword="true"/> when the live session runs the C# guest in-process (debuggable, not sandboxed).
    /// Server validation always replays on the sandboxed Wasmtime artifact.
    /// </summary>
    public bool UsesInProcessGuest { get; }

    public TermFarm2SessionController(TermFarm2Catalog catalog, TermFarm2SessionOptions? options = null)
    {
        Catalog = catalog ?? throw new ArgumentNullException(nameof(catalog));
        UsesInProcessGuest = options?.InProcessGuest ?? false;
        _liveSandboxFactory = UsesInProcessGuest
            ? new InProcessGuestSandboxFactory(
                Path.Combine(AppContext.BaseDirectory, InProcessGuestAssemblyFileName),
                InProcessGuestInstanceTypeName)
            : _serverSandboxFactory;
        _artifactStore = Catalog.CreateTrustedArtifactStore();
        _sequencer = new QueueSequencer(
            _artifactStore,
            _liveSandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });
    }

    public static TermFarm2SessionController CreateDefault() =>
        new(TermFarm2Catalog.LoadDefault());

    public bool IsOverlayActive(string overlayId) => _activeOverlayIds.Contains(overlayId);

    public IReadOnlyList<string> GetActiveStaticDataNamespaces() =>
        _sequencer.GetActiveStaticDataNamespaces();

    public IReadOnlyList<StaticDataPack> GetActiveStaticDataPacks(string @namespace) =>
        _sequencer.GetStaticDataPacks(@namespace);

    public bool TryGetLatestStaticData(string @namespace, out StaticDataPack? pack) =>
        _sequencer.TryGetLatestStaticData(@namespace, out pack);

    public void StartNewSession(ulong seed, string sessionId = "termfarm2-offline-01")
    {
        ResetSequencer();

        Dispatch(0, new InitSessionCommand(sessionId, seed, GuestExecutionProfile, StructuredValue.Empty));
        Dispatch(0, new LoadLogicCommand(Catalog.LogicDigest));

        foreach (LoadStaticDataCommand loadCmd in Catalog.Inner.CreateBootstrapStaticDataCommands())
        {
            Dispatch(0, loadCmd);
        }

        Dispatch(0, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
    }

    /// <summary>
    /// Advances the UI display tick by <paramref name="deltaSeconds"/> in real time.
    /// Respects Call-Trace Equivalence: calls into WASM <c>AdvanceClock</c> ONLY when
    /// <c>DisplayTick &gt;= NextEventTick</c>, making zero WASM calls on idle frames!
    /// </summary>
    public IReadOnlyList<string> TickRealTime(ulong deltaSeconds = 1)
    {
        DisplayTick += deltaSeconds;
        if (_sequencer.NextEventTick is ulong dueTick && DisplayTick >= dueTick)
        {
            ResponseEnvelope advanceResp = Dispatch(DisplayTick, new AdvanceClockCommand());
            Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
            return ExtractEventMessages(advanceResp.ScheduledSteps);
        }

        return [];
    }

    /// <summary>
    /// Fast-forwards logical time by <paramref name="deltaTicks"/> in O(events) WASM calls.
    /// </summary>
    public (ResponseEnvelope AdvanceReceipt, IReadOnlyList<string> Notifications) FastForward(ulong deltaTicks)
    {
        DisplayTick += deltaTicks;
        ResponseEnvelope advanceResp = Dispatch(DisplayTick, new AdvanceClockCommand());
        Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
        return (advanceResp, ExtractEventMessages(advanceResp.ScheduledSteps));
    }

    public (bool Success, string Message) BuySeed(string seedId, uint amount = 1)
    {
        StructuredValue payload = StructuredValueBuilder.Map(
            ("amount", StructuredValueBuilder.U32(amount)),
            ("seed_id", StructuredValueBuilder.Str(seedId))).Build();

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "market.buy", payload));
        return SummarizeDomainOutcome(resp);
    }

    public (bool Success, string Message) PlantSeed(string seedId, uint? plotIndex = null)
    {
        StructuredValue payload = plotIndex is uint idx
            ? StructuredValueBuilder.Map(
                ("plot_index", StructuredValueBuilder.U32(idx)),
                ("seed_id", StructuredValueBuilder.Str(seedId))).Build()
            : StructuredValueBuilder.Map(
                ("seed_id", StructuredValueBuilder.Str(seedId))).Build();

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.plant", payload));
        return SummarizeDomainOutcome(resp);
    }

    public (bool Success, string Message) Harvest(uint? plotIndex = null)
    {
        StructuredValue payload = plotIndex is uint idx
            ? StructuredValueBuilder.Map(("plot_index", StructuredValueBuilder.U32(idx))).Build()
            : StructuredValue.Empty;

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.harvest", payload));
        return SummarizeDomainOutcome(resp);
    }

    public (bool Success, string Message) SellCrops(string? cropId = null, uint amount = 0)
    {
        StructuredValue payload = cropId is not null
            ? StructuredValueBuilder.Map(
                ("amount", StructuredValueBuilder.U32(amount)),
                ("crop_id", StructuredValueBuilder.Str(cropId))).Build()
            : StructuredValue.Empty;

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "inventory.sell", payload));
        return SummarizeDomainOutcome(resp);
    }

    public (bool Success, string Message) BuyPlot()
    {
        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.buy-plot", StructuredValue.Empty));
        return SummarizeDomainOutcome(resp);
    }

    public (bool Success, string Message) RotateMarketNow()
    {
        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "market.rotate", StructuredValue.Empty));
        return SummarizeDomainOutcome(resp);
    }

    /// <summary>
    /// Applies a catalog-published live-ops <c>LoadStaticData</c> overlay pack in-band.
    /// </summary>
    public (bool Success, string Message) ApplyLiveOpsOverlay(string overlayId)
    {
        StaticDataPackArtifact? overlay = Catalog.FindOverlayById(overlayId);
        if (overlay is null)
        {
            return (false, $"Unknown live-ops overlay '{overlayId}'.");
        }

        ResponseEnvelope resp = Dispatch(
            DisplayTick,
            new LoadStaticDataCommand(
                overlay.Namespace,
                overlay.SchemaVersion,
                overlay.Digest,
                overlay.Mode));

        if (resp.Status != OutcomeStatus.Applied)
        {
            return (false, $"Failed to apply live-ops overlay '{overlay.Title}'.");
        }

        _activeOverlayIds.Add(overlay.Id);
        Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
        return (true, overlay.AppliedMessage);
    }

    public Sha256Digest CreateCheckpointSnapshot()
    {
        ResponseEnvelope resp = Dispatch(DisplayTick, new CreateSnapshotCommand());
        if (resp.Status != OutcomeStatus.Applied || resp.Payload is not ControlAckPayload ack || ack.SnapshotDigest is null)
        {
            throw new InvalidOperationException("Failed to create snapshot.");
        }

        LastSnapshotDigest = ack.SnapshotDigest.Value;
        return ack.SnapshotDigest.Value;
    }

    /// <summary>
    /// Encodes the session's command stream and all required artifacts (both current catalog
    /// and any historical artifacts imported from a replayed archive) into a portable <c>WGQI</c> binary archive.
    /// </summary>
    public byte[] ExportPortableReplayArchive()
    {
        var byDigest = new Dictionary<Sha256Digest, BundledArtifact>();
        foreach (BundledArtifact artifact in _importedArtifacts.Values)
        {
            byDigest[artifact.Digest] = artifact;
        }
        foreach (BundledArtifact artifact in Catalog.BuildBundledArtifacts())
        {
            byDigest[artifact.Digest] = artifact;
        }

        return WireCodec.EncodeCommandQueue(_recordedCommands, byDigest.Values.ToArray());
    }

    public void LoadPortableReplayArchive(ReadOnlySpan<byte> archiveBytes)
    {
        DecodedCommandQueue decoded = WireCodec.DecodeCommandQueue(archiveBytes);
        ResetSequencer();

        foreach (BundledArtifact artifact in decoded.BundledArtifacts)
        {
            _importedArtifacts[artifact.Digest] = artifact;
        }
        _artifactStore.ImportBundledArtifacts(decoded.BundledArtifacts, markTrusted: true);

        foreach (CommandEnvelope cmd in decoded.Commands)
        {
            DisplayTick = cmd.LogicalTick;
            ResponseEnvelope resp = ExecuteAndRecord(cmd);
            if (_sequencer.State == SequencerState.Faulted)
            {
                string detail = DescribeResponse(resp);
                ResetSequencer();
                throw new InvalidOperationException(
                    $"Failed to replay saved command #{cmd.Sequence} ({DescribeCommand(cmd.Command)}): {detail}");
            }
        }

        if (_sequencer.State != SequencerState.Active)
        {
            SequencerState badState = _sequencer.State;
            ResetSequencer();
            throw new InvalidOperationException(
                $"Replayed archive did not reach Active sequencer state (state={badState}).");
        }

        // If the archive was recorded with an older logic component, deterministically upgrade
        // in-band to the current Rust catalog component via WasmGameQueue's UpgradeLogic protocol.
        if (_sequencer.ActiveLogicDigest is Sha256Digest activeDigest && activeDigest != Catalog.LogicDigest)
        {
            ResponseEnvelope upgradeResp = Dispatch(
                DisplayTick,
                new UpgradeLogicCommand(Catalog.LogicDigest, StructuredValue.Empty));
            if (upgradeResp.Status != OutcomeStatus.Applied)
            {
                string detail = DescribeResponse(upgradeResp);
                ResetSequencer();
                throw new InvalidOperationException($"Failed to migrate saved session to current game logic: {detail}");
            }
        }

        // Always refresh the current FarmView from the active Rust component after replay/upgrade.
        Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
    }

    /// <summary>
    /// Simulates uploading only the compact <c>WGQI</c> command envelopes (referencing 32-byte SHA-256 digests)
    /// to an authoritative validation server enforcing a strict GaaS Trusted Artifact Catalog.
    /// </summary>
    public ServerValidationReport ValidateSessionOnAuthoritativeServer()
    {
        byte[] clientUploadBytes = WireCodec.EncodeCommandQueue(_recordedCommands, bundledArtifacts: null);
        DecodedCommandQueue serverDecoded = WireCodec.DecodeCommandQueue(clientUploadBytes);

        // Server maintains its own trusted catalog independently of the client
        // (plus any historical artifacts that were imported from a migrated archive).
        ContentAddressedArtifactStore serverCatalog = Catalog.CreateTrustedArtifactStore();
        if (_importedArtifacts.Count > 0)
        {
            serverCatalog.ImportBundledArtifacts(_importedArtifacts.Values, markTrusted: true);
        }
        using var serverSequencer = new QueueSequencer(
            serverCatalog,
            _serverSandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });

        var sw = Stopwatch.StartNew();
        IReadOnlyList<ResponseEnvelope> serverResponses = serverSequencer.ProcessQueue(serverDecoded.Commands);
        sw.Stop();

        int serverSteppedEvents = serverResponses.Sum(r => r.ScheduledSteps.Count);

        Sha256Digest clientTranscript = RollingTranscriptDigest;
        Sha256Digest serverTranscript = serverSequencer.RollingTranscriptDigest;

        Sha256Digest clientState = _recordedResponses.LastOrDefault(r => r.PostStateDigest.HasValue)?.PostStateDigest ?? Sha256Digest.Zero;
        Sha256Digest serverState = serverResponses.LastOrDefault(r => r.PostStateDigest.HasValue)?.PostStateDigest ?? Sha256Digest.Zero;

        bool valid = serverSequencer.State == SequencerState.Active &&
                     clientTranscript == serverTranscript &&
                     clientState == serverState;

        string summary = valid
            ? $"VERIFIED: {serverResponses.Count} commands across {DisplayTick:N0} ticks replayed in {serverSteppedEvents} event jump(s) ({sw.Elapsed.TotalMilliseconds:F1} ms). State & transcript SHA-256 match bit-for-bit."
            : $"DIVERGENCE DETECTED: Client ({clientTranscript.ToHex()[..12]}…) != Server ({serverTranscript.ToHex()[..12]}…).";

        return new ServerValidationReport(
            valid,
            serverResponses.Count,
            DisplayTick,
            serverSteppedEvents,
            clientState,
            serverState,
            clientTranscript,
            serverTranscript,
            sw.Elapsed,
            summary);
    }

    private void ResetSequencer()
    {
        _sequencer.Dispose();
        _recordedCommands.Clear();
        _recordedResponses.Clear();
        _activityLog.Clear();
        _activeOverlayIds.Clear();
        _importedArtifacts.Clear();
        CurrentFarm = FarmView.Empty;
        TotalAutonomousEventSteps = 0;
        DisplayTick = 0;
        LastSnapshotDigest = null;

        _artifactStore = Catalog.CreateTrustedArtifactStore();
        _sequencer = new QueueSequencer(
            _artifactStore,
            _liveSandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });
    }

    private ResponseEnvelope Dispatch(ulong tick, QueueCommandPayload payload)
    {
        ulong seq = _sequencer.ExpectedSequence;
        var envelope = new CommandEnvelope(seq, tick, payload);
        return ExecuteAndRecord(envelope);
    }

    private ResponseEnvelope ExecuteAndRecord(CommandEnvelope envelope)
    {
        ResponseEnvelope response = _sequencer.ProcessCommand(envelope);
        _recordedCommands.Add(envelope);
        _recordedResponses.Add(response);
        TotalAutonomousEventSteps += response.ScheduledSteps.Count;

        if (response.Status == OutcomeStatus.Applied && response.Payload is DomainAppliedPayload applied)
        {
            CurrentFarm = FarmView.FromStructuredValue(applied.Response);
        }

        if (envelope.Command is LoadStaticDataCommand ld &&
            Catalog.FindOverlayByDigest(ld.ContentDigest) is StaticDataPackArtifact overlay)
        {
            _activeOverlayIds.Add(overlay.Id);
        }

        _activityLog.Add(new QueueActivityEntry(
            envelope.Sequence,
            envelope.LogicalTick,
            DescribeCommand(envelope.Command),
            response.Status,
            DescribeResponse(response),
            response.ScheduledSteps.Count,
            response.NextEventTick));

        return response;
    }

    private (bool Success, string Message) SummarizeDomainOutcome(ResponseEnvelope resp)
    {
        if (resp.Status == OutcomeStatus.Applied)
        {
            string msg = CurrentFarm.ActionMessage;
            return (true, string.IsNullOrEmpty(msg) ? "Applied." : msg);
        }
        if (resp.Payload is DomainRejectedPayload rej)
        {
            return (false, $"{rej.Rejection.Message} ({rej.Rejection.Code})");
        }
        if (resp.Payload is LifecycleFaultPayload lf)
        {
            return (false, $"Lifecycle fault: {lf.Failure.Message}");
        }
        return (false, $"Execution fault: {resp.Status}");
    }

    private static IReadOnlyList<string> ExtractEventMessages(IReadOnlyList<ScheduledEventStep> steps)
    {
        var messages = new List<string>();
        foreach (ScheduledEventStep step in steps)
        {
            foreach (DomainEvent ev in step.Events)
            {
                string? msg = ev.Payload.GetStr(0, "message");
                if (!string.IsNullOrEmpty(msg))
                {
                    messages.Add(msg);
                }
            }
        }
        return messages;
    }

    private static string DescribeCommand(QueueCommandPayload cmd) => cmd switch
    {
        InitSessionCommand i => $"InitSession(\"{i.SessionId}\", seed={i.InitialSeed})",
        LoadLogicCommand l => $"LoadLogic({l.LogicDigest.ToHex()[..10]}…)",
        LoadStaticDataCommand d => $"LoadStaticData(\"{d.Namespace}\", {d.Mode})",
        RemoveStaticDataCommand r => $"RemoveStaticData(\"{r.Namespace}\")",
        DomainQueueCommand dom => $"Domain(\"{dom.CommandKind}\")",
        AdvanceClockCommand => "AdvanceClock",
        UpgradeLogicCommand u => $"UpgradeLogic({u.TargetLogicDigest.ToHex()[..10]}…)",
        CreateSnapshotCommand => "CreateSnapshot",
        RestoreSnapshotCommand rs => $"RestoreSnapshot({rs.SnapshotDigest.ToHex()[..10]}…)",
        AssertStateHashCommand => "AssertStateHash",
        _ => cmd.Kind.ToString(),
    };

    private static string DescribeResponse(ResponseEnvelope resp) => resp.Payload switch
    {
        ControlAckPayload ack => ack.SnapshotDigest is Sha256Digest snap
            ? $"Snapshot {snap.ToHex()[..12]}…"
            : $"Ack {ack.AcknowledgedCommand}",
        DomainAppliedPayload app => $"{app.Events.Count} domain event(s)",
        DomainRejectedPayload rej => $"{rej.Rejection.Code}: {rej.Rejection.Message}",
        LifecycleFaultPayload lf => $"{lf.Failure.Code}: {lf.Failure.Message}",
        TrapFaultPayload tf => $"Trap: {tf.TrapCode}",
        _ => resp.Status.ToString(),
    };

    public void Dispose() => _sequencer.Dispose();
}
