using R3;
using TermFarm2.Client;
using Termina.Input;
using Termina.Reactive;
using WasmGameQueue.Protocol;

namespace TermFarm2.Cli;

/// <summary>
/// Reactive MVVM ViewModel driving the Termina TUI over <see cref="TermFarm2SessionController"/>.
/// Contains zero game balance data or simulation math — all rules execute in the C# WASM component.
/// </summary>
public sealed class TermFarm2TuiViewModel : ReactiveViewModel
{
    private readonly Lock _sessionLock = new();
    private readonly TermFarm2SessionController _session;
    private readonly TermFarm2CliOptions _options;
    private readonly TimeProvider _timeProvider;

    private TermFarm2Tab _activeTab = TermFarm2Tab.Farm;
    private bool _liveClockRunning;
    private string? _selectedSeedId;
    private TuiNotice _notice = TuiSnapshot.Initial.Notice;
    private ServerValidationReport? _lastValidation;
    private bool _initialized;

    public ReactiveProperty<TuiSnapshot> State { get; } = new(TuiSnapshot.Initial);

    public TermFarm2TuiViewModel(
        TermFarm2SessionController session,
        TermFarm2CliOptions options,
        TimeProvider? timeProvider = null)
    {
        _session = session ?? throw new ArgumentNullException(nameof(session));
        _options = options ?? throw new ArgumentNullException(nameof(options));
        _timeProvider = timeProvider ?? TimeProvider.System;
        _liveClockRunning = options.EnableLiveClock;
    }

    public override void OnActivated()
    {
        lock (_sessionLock)
        {
            if (!_initialized)
            {
                InitializeSessionLocked();
                if (_session.UsesInProcessGuest)
                {
                    _notice = _notice with
                    {
                        Title = $"{_notice.Title} [IN-PROCESS GUEST: debug, not sandboxed]",
                        Severity = NoticeSeverity.Warning,
                    };
                }
                _initialized = true;
            }
            PublishSnapshotLocked();
        }

        Input.OfType<IInputEvent, KeyPressed>()
            .Subscribe(HandleKeyPress)
            .DisposeWith(Subscriptions);

        Observable.Interval(TimeSpan.FromSeconds(1), _timeProvider)
            .Subscribe(_ => OnLiveTick())
            .DisposeWith(Subscriptions);
    }

    private void InitializeSessionLocked()
    {
        string? savePath = _options.SaveFilePath;
        if (!_options.StartFresh && !string.IsNullOrEmpty(savePath) && File.Exists(savePath))
        {
            try
            {
                _session.LoadPortableReplayArchive(File.ReadAllBytes(savePath));
                _notice = new TuiNotice(
                    "Session Restored",
                    $"Replayed saved command queue ({_session.RecordedCommands.Count} commands).",
                    NoticeSeverity.Success);
                return;
            }
            catch (Exception ex)
            {
                _session.StartNewSession(_options.InitialSeed);
                SaveArchiveQuietlyLocked();
                _notice = new TuiNotice(
                    "Started Fresh Session",
                    $"Could not replay prior save ({ex.Message}); started a fresh farm.",
                    NoticeSeverity.Warning);
                return;
            }
        }

        _session.StartNewSession(_options.InitialSeed);
        _notice = new TuiNotice(
            "Welcome to TermFarm2!",
            "Buy seeds [1/2/3], plant [P], harvest [H], sell [S], warp time [W/T], or verify queue [V].",
            NoticeSeverity.Info);
    }

    private void OnLiveTick()
    {
        lock (_sessionLock)
        {
            if (!_liveClockRunning)
            {
                return;
            }

            IReadOnlyList<string> notes = _session.TickRealTime(1);
            if (notes.Count > 0)
            {
                _notice = new TuiNotice("Autonomous Event", string.Join("  •  ", notes), NoticeSeverity.Info);
                SaveArchiveQuietlyLocked();
            }

            PublishSnapshotLocked();
        }
    }

    private void HandleKeyPress(KeyPressed key)
    {
        bool shouldShutdown = false;

        lock (_sessionLock)
        {
            ConsoleKeyInfo info = key.KeyInfo;
            bool shift = (info.Modifiers & ConsoleModifiers.Shift) != 0;

            switch (info.Key)
            {
                case ConsoleKey.Q:
                case ConsoleKey.Escape:
                    SaveArchiveQuietlyLocked();
                    shouldShutdown = true;
                    break;

                case ConsoleKey.Tab:
                    _activeTab = shift
                        ? (TermFarm2Tab)(((int)_activeTab + 3) % 4)
                        : (TermFarm2Tab)(((int)_activeTab + 1) % 4);
                    break;

                case ConsoleKey.F1:
                    _activeTab = TermFarm2Tab.Farm;
                    break;
                case ConsoleKey.F2:
                    _activeTab = TermFarm2Tab.Inventory;
                    break;
                case ConsoleKey.F3:
                    _activeTab = TermFarm2Tab.Market;
                    break;
                case ConsoleKey.F4:
                    _activeTab = TermFarm2Tab.Queue;
                    break;

                case ConsoleKey.LeftArrow:
                case ConsoleKey.Oem4: // '['
                    CycleSelectedSeedLocked(-1);
                    break;

                case ConsoleKey.RightArrow:
                case ConsoleKey.Oem6: // ']'
                    CycleSelectedSeedLocked(+1);
                    break;

                case ConsoleKey.D1:
                case ConsoleKey.NumPad1:
                    BuyMarketSlotLocked(0, shift ? 5u : 1u);
                    break;
                case ConsoleKey.D2:
                case ConsoleKey.NumPad2:
                    BuyMarketSlotLocked(1, shift ? 5u : 1u);
                    break;
                case ConsoleKey.D3:
                case ConsoleKey.NumPad3:
                    BuyMarketSlotLocked(2, shift ? 5u : 1u);
                    break;

                case ConsoleKey.P:
                    PlantSelectedSeedLocked();
                    break;

                case ConsoleKey.H:
                    ApplyActionOutcomeLocked(_session.Harvest());
                    break;

                case ConsoleKey.S:
                    ApplyActionOutcomeLocked(_session.SellCrops());
                    break;

                case ConsoleKey.N:
                    ApplyActionOutcomeLocked(_session.BuyPlot());
                    break;

                case ConsoleKey.R:
                    ApplyActionOutcomeLocked(_session.RotateMarketNow());
                    break;

                case ConsoleKey.Spacebar:
                    _liveClockRunning = !_liveClockRunning;
                    _notice = new TuiNotice(
                        _liveClockRunning ? "Live Clock Resumed" : "Live Clock Paused",
                        _liveClockRunning ? "Advancing 1 tick/sec (0 WASM calls on idle seconds)." : "Use [W] +5m or [T] +Rotation to fast-forward.",
                        NoticeSeverity.Info);
                    break;

                case ConsoleKey.M:
                    FastForwardLocked(60);
                    break;

                case ConsoleKey.W:
                case ConsoleKey.OemPlus:
                case ConsoleKey.Add:
                    FastForwardLocked(300);
                    break;

                case ConsoleKey.T:
                    FastForwardLocked(Math.Max(1UL, _session.CurrentFarm.MarketRotationTicks));
                    break;

                case ConsoleKey.V:
                    ValidateOnServerLocked();
                    break;

                case ConsoleKey.O:
                    ApplyNextOverlayLocked();
                    break;

                case ConsoleKey.C:
                    Sha256Digest snap = _session.CreateCheckpointSnapshot();
                    SaveArchiveQuietlyLocked();
                    _notice = new TuiNotice(
                        "Snapshot Created",
                        $"WGQS state snapshot {snap.ToHex()[..16]}… committed to queue.",
                        NoticeSeverity.Success);
                    break;

                case ConsoleKey.X:
                    _session.StartNewSession((ulong)Random.Shared.NextInt64(1, long.MaxValue));
                    _lastValidation = null;
                    SaveArchiveQuietlyLocked();
                    _notice = new TuiNotice(
                        "New Farm Initialized",
                        $"Bootstrapped fresh session with {_session.CurrentFarm.Coins} coins and {_session.CurrentFarm.TotalPlots} plots.",
                        NoticeSeverity.Info);
                    break;

                default:
                    // Handle shifted symbol keys (!, @, #) across terminal emulators
                    switch (info.KeyChar)
                    {
                        case '!': BuyMarketSlotLocked(0, 5u); break;
                        case '@': BuyMarketSlotLocked(1, 5u); break;
                        case '#': BuyMarketSlotLocked(2, 5u); break;
                    }
                    break;
            }

            if (!shouldShutdown)
            {
                PublishSnapshotLocked();
            }
        }

        if (shouldShutdown)
        {
            Shutdown();
        }
    }

    private void BuyMarketSlotLocked(int slotIndex, uint amount)
    {
        IReadOnlyList<MarketListingView> listings = _session.CurrentFarm.MarketListings;
        if (slotIndex < 0 || slotIndex >= listings.Count)
        {
            _notice = new TuiNotice("Market Empty", $"No seed in market slot #{slotIndex + 1}.", NoticeSeverity.Warning);
            return;
        }

        string seedId = listings[slotIndex].Id;
        (bool ok, string msg) = _session.BuySeed(seedId, amount);
        if (ok)
        {
            _selectedSeedId = seedId;
        }
        ApplyActionOutcomeLocked((ok, msg));
    }

    private void PlantSelectedSeedLocked()
    {
        EnsureValidSelectedSeedLocked();
        if (_selectedSeedId is null)
        {
            _notice = new TuiNotice("No Seeds Owned", "Buy seeds from the Market [1/2/3] before planting.", NoticeSeverity.Warning);
            return;
        }

        ApplyActionOutcomeLocked(_session.PlantSeed(_selectedSeedId));
    }

    private void CycleSelectedSeedLocked(int delta)
    {
        IReadOnlyList<SeedStackView> seeds = _session.CurrentFarm.Seeds;
        if (seeds.Count == 0)
        {
            _selectedSeedId = null;
            return;
        }

        int currentIdx = -1;
        for (int i = 0; i < seeds.Count; i++)
        {
            if (string.Equals(seeds[i].Id, _selectedSeedId, StringComparison.Ordinal))
            {
                currentIdx = i;
                break;
            }
        }

        int nextIdx = currentIdx < 0
            ? 0
            : (currentIdx + delta + seeds.Count) % seeds.Count;
        _selectedSeedId = seeds[nextIdx].Id;
        _notice = new TuiNotice("Selected Seed", $"{seeds[nextIdx].Icon} {seeds[nextIdx].Id} ({seeds[nextIdx].Amount}x owned)", NoticeSeverity.Info);
    }

    private void FastForwardLocked(ulong seconds)
    {
        (ResponseEnvelope receipt, IReadOnlyList<string> notes) = _session.FastForward(seconds);
        string msg = notes.Count > 0
            ? $"{string.Join("  •  ", notes)} ({receipt.ScheduledSteps.Count} WASM step(s) for {seconds:N0} ticks)"
            : $"Skipped {seconds:N0} idle ticks in {receipt.ScheduledSteps.Count} WASM step(s).";
        _notice = new TuiNotice($"Fast-Forwarded +{FarmView.FormatDuration(seconds)}", msg, NoticeSeverity.Info);
        SaveArchiveQuietlyLocked();
    }

    private void ValidateOnServerLocked()
    {
        ServerValidationReport report = _session.ValidateSessionOnAuthoritativeServer();
        _lastValidation = report;
        _notice = new TuiNotice(
            report.IsValid ? "Server Validation Passed" : "Server Validation Failed",
            report.Summary,
            report.IsValid ? NoticeSeverity.Success : NoticeSeverity.Error);
    }

    private void ApplyNextOverlayLocked()
    {
        StaticDataPackArtifact? nextOverlay = _session.Catalog.LiveOpsOverlays
            .FirstOrDefault(o => !_session.IsOverlayActive(o.Id));

        if (nextOverlay is null)
        {
            _notice = new TuiNotice("Live-Ops Overlays", "All catalog live-ops overlays are already active.", NoticeSeverity.Info);
            return;
        }

        ApplyActionOutcomeLocked(_session.ApplyLiveOpsOverlay(nextOverlay.Id));
    }

    private void ApplyActionOutcomeLocked((bool Success, string Message) outcome)
    {
        _notice = new TuiNotice(
            outcome.Success ? "Action Applied" : "Rule Rejected (State Unchanged)",
            outcome.Message,
            outcome.Success ? NoticeSeverity.Success : NoticeSeverity.Warning);
        SaveArchiveQuietlyLocked();
    }

    private void EnsureValidSelectedSeedLocked()
    {
        IReadOnlyList<SeedStackView> seeds = _session.CurrentFarm.Seeds;
        if (_selectedSeedId is null || !seeds.Any(s => string.Equals(s.Id, _selectedSeedId, StringComparison.Ordinal)))
        {
            _selectedSeedId = seeds.FirstOrDefault()?.Id;
        }
    }

    private void PublishSnapshotLocked()
    {
        EnsureValidSelectedSeedLocked();

        OverlayStatusView[] overlays = _session.Catalog.LiveOpsOverlays
            .Select(o => new OverlayStatusView(o.Id, o.Title, o.Icon, _session.IsOverlayActive(o.Id)))
            .ToArray();

        QueueActivityEntry[] recent = _session.ActivityLog
            .TakeLast(12)
            .Reverse()
            .ToArray();

        State.Value = new TuiSnapshot(
            _activeTab,
            _session.CurrentFarm,
            _session.DisplayTick,
            _session.NextEventTick,
            _liveClockRunning,
            _selectedSeedId,
            _session.RecordedCommands.Count,
            _session.TotalAutonomousEventSteps,
            _session.LogicDigest,
            _session.RollingTranscriptDigest,
            _session.LastSnapshotDigest,
            overlays,
            recent,
            _notice,
            _lastValidation);
    }

    private void SaveArchiveQuietlyLocked()
    {
        string? savePath = _options.SaveFilePath;
        if (string.IsNullOrEmpty(savePath))
        {
            return;
        }

        try
        {
            string? dir = Path.GetDirectoryName(savePath);
            if (!string.IsNullOrEmpty(dir))
            {
                Directory.CreateDirectory(dir);
            }
            File.WriteAllBytes(savePath, _session.ExportPortableReplayArchive());
        }
        catch
        {
            // Non-fatal local autosave failure
        }
    }

    public override void Dispose()
    {
        lock (_sessionLock)
        {
            SaveArchiveQuietlyLocked();
        }
        State.Dispose();
        base.Dispose();
    }
}
