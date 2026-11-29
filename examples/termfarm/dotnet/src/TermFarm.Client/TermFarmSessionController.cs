using System.Diagnostics;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Artifacts;
using WasmGameQueue.Runtime.Sequencer;
using WasmGameQueue.Runtime.Wasmtime;

namespace TermFarm.Client;

/// <summary>
/// High-level game session controller connecting a UI front-end to <see cref="QueueSequencer"/>
/// and the compiled Rust <c>termfarm_logic.wasm</c> WebAssembly Component.
/// </summary>
public sealed class TermFarmSessionController : IDisposable
{
    private readonly ReadOnlyMemory<byte> _logicWasmBytes;
    private readonly WasmtimeComponentSandboxFactory _sandboxFactory = new();
    private readonly List<CommandEnvelope> _recordedCommands = [];
    private readonly List<ResponseEnvelope> _recordedResponses = [];
    private readonly List<QueueActivityEntry> _activityLog = [];

    private ContentAddressedArtifactStore _artifactStore;
    private QueueSequencer _sequencer;
    private Sha256Digest _logicDigest;
    private Sha256Digest _baseCropsDigest;
    private Sha256Digest _economyDigest;
    private Sha256Digest _harvestFestivalOverlayDigest;

    public FarmView CurrentFarm { get; private set; } = FarmView.Empty;
    public ulong DisplayTick { get; private set; }
    public int TotalAutonomousEventSteps { get; private set; }
    public bool HarvestFestivalActive { get; private set; }
    public Sha256Digest? LastSnapshotDigest { get; private set; }

    public IReadOnlyList<CommandEnvelope> RecordedCommands => _recordedCommands;
    public IReadOnlyList<ResponseEnvelope> RecordedResponses => _recordedResponses;
    public IReadOnlyList<QueueActivityEntry> ActivityLog => _activityLog;

    public Sha256Digest LogicDigest => _logicDigest;
    public ulong? NextEventTick => _sequencer.NextEventTick;
    public Sha256Digest RollingTranscriptDigest => _sequencer.RollingTranscriptDigest;
    public ComponentDescriptor? ComponentInfo => _sequencer.ActiveComponentDescriptor;

    public TermFarmSessionController(ReadOnlyMemory<byte> logicWasmBytes)
    {
        _logicWasmBytes = logicWasmBytes;
        _artifactStore = CreateInitializedStore(out _logicDigest, out _baseCropsDigest, out _economyDigest, out _harvestFestivalOverlayDigest);
        _sequencer = new QueueSequencer(
            _artifactStore,
            _sandboxFactory,
            new QueueSequencerOptions { EmitStateHashEveryCommand = true });
    }

    public static string ResolveDefaultWasmPath()
    {
        string alongsideExe = Path.Combine(AppContext.BaseDirectory, "termfarm_logic.wasm");
        if (File.Exists(alongsideExe))
        {
            return alongsideExe;
        }

        string? dir = AppContext.BaseDirectory;
        while (dir is not null)
        {
            string candidate = Path.Combine(dir, "examples", "termfarm", "artifacts", "termfarm_logic.wasm");
            if (File.Exists(candidate))
            {
                return candidate;
            }
            dir = Directory.GetParent(dir)?.FullName;
        }

        throw new FileNotFoundException("Could not locate termfarm_logic.wasm.");
    }

    public void StartNewSession(ulong seed, string sessionId = "termfarm-offline-01")
    {
        ResetSequencer();

        Dispatch(0, new InitSessionCommand(sessionId, seed, ExecutionProfile.Default, StructuredValue.Empty));
        Dispatch(0, new LoadLogicCommand(_logicDigest));
        Dispatch(0, new LoadStaticDataCommand(
            TermFarmStaticData.EconomyNamespace,
            new SemVer(1, 0, 0),
            _economyDigest,
            DataLoadMode.ReplaceAll));
        Dispatch(0, new LoadStaticDataCommand(
            TermFarmStaticData.CropsNamespace,
            new SemVer(1, 0, 0),
            _baseCropsDigest,
            DataLoadMode.ReplaceAll));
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
            // Refresh FarmView snapshot after autonomous events (crop matured / market rotated)
            Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
            return FormatAutonomousEvents(advanceResp.ScheduledSteps);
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
        return (advanceResp, FormatAutonomousEvents(advanceResp.ScheduledSteps));
    }

    public (bool Success, string Message) BuySeed(string seedId, uint amount = 1)
    {
        StructuredValue payload = StructuredValueBuilder.Map(
            ("amount", StructuredValueBuilder.U32(amount)),
            ("seed_id", StructuredValueBuilder.Str(seedId))).Build();

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "market.buy", payload));
        return SummarizeDomainOutcome(resp, $"Bought {amount}x {seedId} seeds.");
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
        return SummarizeDomainOutcome(resp, $"Planted {seedId}.");
    }

    public (bool Success, string Message) Harvest(uint? plotIndex = null)
    {
        StructuredValue payload = plotIndex is uint idx
            ? StructuredValueBuilder.Map(("plot_index", StructuredValueBuilder.U32(idx))).Build()
            : StructuredValue.Empty;

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.harvest", payload));
        if (resp.Status == OutcomeStatus.Applied && resp.Payload is DomainAppliedPayload applied)
        {
            var parts = new List<string>();
            foreach (DomainEvent ev in applied.Events)
            {
                if (ev.EventKind == "crop.harvested")
                {
                    uint amt = FarmViewDecoder.GetU32(ev.Payload, 0, "amount");
                    string icon = FarmViewDecoder.GetStr(ev.Payload, 0, "icon") ?? "🌾";
                    string cid = FarmViewDecoder.GetStr(ev.Payload, 0, "crop_id") ?? "";
                    parts.Add($"+{amt} {icon} {cid}");
                }
            }
            return (true, $"Harvested {string.Join(", ", parts)}!");
        }

        return SummarizeDomainOutcome(resp, "Harvested mature crops.");
    }

    public (bool Success, string Message) SellCrops(string? cropId = null, uint amount = 0)
    {
        StructuredValue payload = cropId is not null
            ? StructuredValueBuilder.Map(
                ("amount", StructuredValueBuilder.U32(amount)),
                ("crop_id", StructuredValueBuilder.Str(cropId))).Build()
            : StructuredValue.Empty;

        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "inventory.sell", payload));
        if (resp.Status == OutcomeStatus.Applied && resp.Payload is DomainAppliedPayload applied)
        {
            uint totalCoins = 0;
            uint totalItems = 0;
            foreach (DomainEvent ev in applied.Events)
            {
                if (ev.EventKind == "crop.sold")
                {
                    totalCoins += FarmViewDecoder.GetU32(ev.Payload, 0, "total_coins");
                    totalItems += FarmViewDecoder.GetU32(ev.Payload, 0, "amount");
                }
            }
            return (true, $"Sold {totalItems} crop(s) for {totalCoins} coins!");
        }

        return SummarizeDomainOutcome(resp, "Sold crops.");
    }

    public (bool Success, string Message) BuyPlot()
    {
        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.buy-plot", StructuredValue.Empty));
        return SummarizeDomainOutcome(resp, $"Purchased plot #{CurrentFarm.TotalPlots}!");
    }

    public (bool Success, string Message) RotateMarketNow()
    {
        ResponseEnvelope resp = Dispatch(DisplayTick, new DomainQueueCommand("farmer", "market.rotate", StructuredValue.Empty));
        return SummarizeDomainOutcome(resp, "Market rotated with fresh seeds and modifiers!");
    }

    /// <summary>
    /// Applies an in-band GaaS <c>LoadStaticData</c> overlay adding <c>pumpkin</c> and festival crop prices.
    /// </summary>
    public (bool Success, string Message) ApplyHarvestFestivalOverlay()
    {
        ResponseEnvelope resp = Dispatch(
            DisplayTick,
            new LoadStaticDataCommand(
                TermFarmStaticData.CropsNamespace,
                new SemVer(1, 1, 0),
                _harvestFestivalOverlayDigest,
                DataLoadMode.Overlay));

        if (resp.Status != OutcomeStatus.Applied)
        {
            return (false, "Failed to apply Harvest Festival static data overlay.");
        }

        HarvestFestivalActive = true;
        Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
        return (true, "Live-Ops Static Data Overlay applied: 🎃 Pumpkin added & berry/melon sell prices boosted!");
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
    /// Encodes the session's command stream and static data artifacts into a portable <c>WGQI</c> binary archive.
    /// </summary>
    public byte[] ExportPortableReplayArchive()
    {
        BundledArtifact[] artifacts =
        [
            new(BundledArtifactKind.WasmComponent, _logicDigest, _logicWasmBytes),
            new(BundledArtifactKind.StaticDataValue, _economyDigest,
                WireCodec.EncodeStructuredValuePayload(TermFarmStaticData.BuildDefaultEconomyPack())),
            new(BundledArtifactKind.StaticDataValue, _baseCropsDigest,
                WireCodec.EncodeStructuredValuePayload(TermFarmStaticData.BuildDefaultCropsPack())),
            new(BundledArtifactKind.StaticDataValue, _harvestFestivalOverlayDigest,
                WireCodec.EncodeStructuredValuePayload(TermFarmStaticData.BuildHarvestFestivalOverlayPack())),
        ];

        return WireCodec.EncodeCommandQueue(_recordedCommands, artifacts);
    }

    public void LoadPortableReplayArchive(ReadOnlySpan<byte> archiveBytes)
    {
        DecodedCommandQueue decoded = WireCodec.DecodeCommandQueue(archiveBytes);
        ResetSequencer();
        _artifactStore.ImportBundledArtifacts(decoded.BundledArtifacts, markTrusted: true);

        foreach (CommandEnvelope cmd in decoded.Commands)
        {
            DisplayTick = cmd.LogicalTick;
            ExecuteAndRecord(cmd);
        }

        // Refresh UI state if the last command wasn't already a DomainApplied command
        if (_recordedResponses.Count > 0 && _recordedResponses[^1].Payload is not DomainAppliedPayload)
        {
            Dispatch(DisplayTick, new DomainQueueCommand("farmer", "farm.inspect", StructuredValue.Empty));
        }
    }

    /// <summary>
    /// Simulates uploading only the compact <c>WGQI</c> command envelopes (referencing 32-byte SHA-256 digests)
    /// to an authoritative validation server enforcing a strict GaaS Trusted Artifact Catalog.
    /// </summary>
    public ServerValidationReport ValidateSessionOnAuthoritativeServer()
    {
        // Client uploads ONLY the command frames (zero inline WASM bytes!)
        byte[] clientUploadBytes = WireCodec.EncodeCommandQueue(_recordedCommands, bundledArtifacts: null);
        DecodedCommandQueue serverDecoded = WireCodec.DecodeCommandQueue(clientUploadBytes);

        // Server maintains its own trusted catalog independently of the client
        ContentAddressedArtifactStore serverCatalog = CreateInitializedStore(out _, out _, out _, out _);
        using var serverSequencer = new QueueSequencer(
            serverCatalog,
            _sandboxFactory,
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

    private ContentAddressedArtifactStore CreateInitializedStore(
        out Sha256Digest logicDigest,
        out Sha256Digest baseCropsDigest,
        out Sha256Digest economyDigest,
        out Sha256Digest festivalDigest)
    {
        var store = new ContentAddressedArtifactStore(enforceTrustedCatalog: true);
        logicDigest = store.RegisterLogicComponent(_logicWasmBytes, markTrusted: true);
        baseCropsDigest = store.RegisterStaticData(TermFarmStaticData.BuildDefaultCropsPack(), markTrusted: true);
        economyDigest = store.RegisterStaticData(TermFarmStaticData.BuildDefaultEconomyPack(), markTrusted: true);
        festivalDigest = store.RegisterStaticData(TermFarmStaticData.BuildHarvestFestivalOverlayPack(), markTrusted: true);
        return store;
    }

    private void ResetSequencer()
    {
        _sequencer.Dispose();
        _recordedCommands.Clear();
        _recordedResponses.Clear();
        _activityLog.Clear();
        TotalAutonomousEventSteps = 0;
        DisplayTick = 0;
        HarvestFestivalActive = false;
        LastSnapshotDigest = null;

        _artifactStore = CreateInitializedStore(
            out _logicDigest,
            out _baseCropsDigest,
            out _economyDigest,
            out _harvestFestivalOverlayDigest);
        _sequencer = new QueueSequencer(
            _artifactStore,
            _sandboxFactory,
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
            CurrentFarm = FarmViewDecoder.Decode(applied.Response);
        }

        if (envelope.Command is LoadStaticDataCommand ld && ld.ContentDigest == _harvestFestivalOverlayDigest)
        {
            HarvestFestivalActive = true;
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

    private static (bool Success, string Message) SummarizeDomainOutcome(ResponseEnvelope resp, string okFallback)
    {
        if (resp.Status == OutcomeStatus.Applied)
        {
            return (true, okFallback);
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

    private static IReadOnlyList<string> FormatAutonomousEvents(IReadOnlyList<ScheduledEventStep> steps)
    {
        var messages = new List<string>();
        foreach (ScheduledEventStep step in steps)
        {
            foreach (DomainEvent ev in step.Events)
            {
                if (ev.EventKind == "crop.matured")
                {
                    string icon = FarmViewDecoder.GetStr(ev.Payload, 0, "icon") ?? "🌾";
                    string cid = FarmViewDecoder.GetStr(ev.Payload, 0, "crop_id") ?? "crop";
                    uint plot = FarmViewDecoder.GetU32(ev.Payload, 0, "plot_index") + 1;
                    messages.Add($"[Tick {step.Tick}s] {icon} {cid} on Plot #{plot} is ready to harvest!");
                }
                else if (ev.EventKind == "market.rotated")
                {
                    messages.Add($"[Tick {step.Tick}s] Market rotated with new seeds and prices!");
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
