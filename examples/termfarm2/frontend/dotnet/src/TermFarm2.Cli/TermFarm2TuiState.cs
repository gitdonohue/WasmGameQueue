using TermFarm2.Client;
using WasmGameQueue.Protocol;

namespace TermFarm2.Cli;

public enum TermFarm2Tab
{
    Farm = 0,
    Inventory = 1,
    Market = 2,
    Queue = 3,
}

public enum NoticeSeverity
{
    Info,
    Success,
    Warning,
    Error,
}

public sealed record TuiNotice(string Title, string Message, NoticeSeverity Severity);

public sealed record OverlayStatusView(
    string Id,
    string Title,
    string Icon,
    bool IsActive);

public sealed record TuiSnapshot(
    TermFarm2Tab ActiveTab,
    FarmView Farm,
    ulong DisplayTick,
    ulong? NextEventTick,
    bool LiveClockRunning,
    string? SelectedSeedId,
    int RecordedCommandCount,
    int TotalAutonomousEventSteps,
    Sha256Digest LogicDigest,
    Sha256Digest RollingTranscriptDigest,
    Sha256Digest? LastSnapshotDigest,
    IReadOnlyList<OverlayStatusView> Overlays,
    IReadOnlyList<QueueActivityEntry> RecentActivity,
    TuiNotice Notice,
    ServerValidationReport? LastValidation)
{
    public static TuiSnapshot Initial { get; } = new(
        TermFarm2Tab.Farm,
        FarmView.Empty,
        0,
        null,
        true,
        null,
        0,
        0,
        Sha256Digest.Zero,
        Sha256Digest.Zero,
        null,
        [],
        [],
        new TuiNotice("Starting", "Loading C# WASM game component and static data packs...", NoticeSeverity.Info),
        null);
}
