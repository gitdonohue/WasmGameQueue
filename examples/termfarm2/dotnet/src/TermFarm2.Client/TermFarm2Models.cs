using WasmGameQueue.Protocol;

namespace TermFarm2.Client;

[StructuredValueRecord]
public sealed partial record PlotView(
    uint Index,
    bool IsEmpty,
    bool IsReady,
    string? CropId,
    string? Icon,
    [StructuredField("planted_at")] ulong PlantedAtTick,
    [StructuredField("ready_at")] ulong ReadyAtTick,
    [StructuredField("grow_time")] ulong GrowTimeTicks)
{
    // Idle-frame display projections (zero WASM calls between scheduled events per Call-Trace Equivalence).
    public bool IsReadyAt(ulong displayTick) => !IsEmpty && (IsReady || displayTick >= ReadyAtTick);

    public ulong RemainingTicksAt(ulong displayTick)
    {
        if (IsEmpty || displayTick >= ReadyAtTick) return 0;
        return ReadyAtTick - displayTick;
    }

    public double ProgressPercentAt(ulong displayTick)
    {
        if (IsEmpty) return 0.0;
        if (GrowTimeTicks == 0 || displayTick >= ReadyAtTick) return 100.0;
        if (displayTick <= PlantedAtTick) return 0.0;
        double ratio = (double)(displayTick - PlantedAtTick) / GrowTimeTicks;
        return Math.Clamp(ratio * 100.0, 0.0, 100.0);
    }
}

[StructuredValueRecord]
public sealed partial record SeedStackView(
    string Id,
    string Icon,
    uint Amount);

[StructuredValueRecord]
public sealed partial record CropStackView(
    string Id,
    string Icon,
    uint Amount,
    uint UnitSellPrice,
    uint TotalSellValue);

[StructuredValueRecord]
public sealed partial record MarketListingView(
    string Id,
    string Icon,
    uint BaseBuyPrice,
    uint BaseSellPrice,
    uint BuyPrice,
    uint SellPrice,
    [StructuredField("grow_time")] ulong GrowTimeTicks,
    double Modifier,
    int ProfitPerSeed,
    int TrendPercent,
    bool IsModified);

/// <summary>
/// Canonical farm view returned by the <c>termfarm2-logic</c> WASM component. All game math, derived values,
/// and event summaries are computed in the guest; <c>FromStructuredValue</c> is source-generated.
/// </summary>
[StructuredValueRecord]
public sealed partial record FarmView(
    ulong Tick,
    uint Coins,
    uint TotalPlots,
    uint ReadyToHarvest,
    uint GrowingCrops,
    uint TotalSeeds,
    uint TotalCrops,
    uint TotalBarnValue,
    uint NextPlotPrice,
    double PlotPriceGrowth,
    bool CanBuyPlot,
    uint ManualRotateCost,
    bool CanRotateMarket,
    uint CropCatalogSize,
    double MarketTrend,
    int MarketTrendPercent,
    ulong MarketRotationTicks,
    ulong NextMarketRotationTick,
    string ActionMessage,
    IReadOnlyList<PlotView> Plots,
    IReadOnlyList<SeedStackView> Seeds,
    IReadOnlyList<CropStackView> Crops,
    IReadOnlyList<MarketListingView> MarketListings)
{
    public static FarmView Empty { get; } = new(
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0.0, false, 0, false, 0, 0.0, 0, 0, 0, string.Empty, [], [], [], []);

    public ulong MarketRotationRemainingAt(ulong displayTick) =>
        NextMarketRotationTick > displayTick ? NextMarketRotationTick - displayTick : 0;

    public static string FormatDuration(ulong seconds)
    {
        ulong hours = seconds / 3600;
        ulong minutes = (seconds % 3600) / 60;
        ulong secs = seconds % 60;
        if (hours > 0)
        {
            return $"{hours}h {minutes:D2}m {secs:D2}s";
        }
        if (minutes > 0)
        {
            return $"{minutes}m {secs:D2}s";
        }
        return $"{secs}s";
    }
}

public sealed record QueueActivityEntry(
    ulong Sequence,
    ulong Tick,
    string CommandSummary,
    OutcomeStatus Status,
    string DetailMessage,
    int SteppedAutonomousEvents,
    ulong? NextEventTick);

public sealed record ServerValidationReport(
    bool IsValid,
    int CommandsReplayed,
    ulong ElapsedLogicalTicks,
    int ServerAutonomousEventSteps,
    Sha256Digest ClientStateDigest,
    Sha256Digest ServerStateDigest,
    Sha256Digest ClientTranscriptDigest,
    Sha256Digest ServerTranscriptDigest,
    TimeSpan ReplayDuration,
    string Summary);
