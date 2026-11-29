using WasmGameQueue.Protocol;

namespace TermFarm.Client;

public sealed record PlotView(
    uint Index,
    bool IsEmpty,
    bool IsReady,
    string? CropId,
    string? Icon,
    ulong PlantedAtTick,
    ulong ReadyAtTick,
    ulong GrowTimeTicks)
{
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

public sealed record SeedStackView(
    string Id,
    string Icon,
    uint Amount);

public sealed record CropStackView(
    string Id,
    string Icon,
    uint Amount,
    uint UnitSellPrice)
{
    public uint TotalSellValue => Amount * UnitSellPrice;
}

public sealed record MarketListingView(
    string Id,
    string Icon,
    uint BaseBuyPrice,
    uint BaseSellPrice,
    uint BuyPrice,
    uint SellPrice,
    ulong GrowTimeTicks,
    double Modifier)
{
    public int ProfitPerSeed => (int)SellPrice - (int)BuyPrice;
    public int TrendPercentRounded => (int)Math.Round((Modifier - 1.0) * 100.0);
    public bool IsModified => BuyPrice != BaseBuyPrice;
}

public sealed record FarmView(
    ulong Tick,
    uint Coins,
    uint TotalPlots,
    uint ReadyToHarvest,
    uint GrowingCrops,
    uint TotalSeeds,
    uint TotalCrops,
    uint NextPlotPrice,
    uint ManualRotateCost,
    uint CropCatalogSize,
    double MarketTrend,
    ulong NextMarketRotationTick,
    IReadOnlyList<PlotView> Plots,
    IReadOnlyList<SeedStackView> Seeds,
    IReadOnlyList<CropStackView> Crops,
    IReadOnlyList<MarketListingView> MarketListings)
{
    public static FarmView Empty { get; } = new(
        0, 0, 0, 0, 0, 0, 0, 100, 350, 0, 0.0, 0, [], [], [], []);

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

/// <summary>
/// Parses the structured <c>FarmView</c> arena returned by the Rust <c>termfarm-logic</c> WASM component.
/// </summary>
public static class FarmViewDecoder
{
    public static FarmView Decode(StructuredValue value)
    {
        if (value.IsEmpty)
        {
            return FarmView.Empty;
        }

        ulong tick = GetU64(value, 0, "tick");
        uint coins = GetU32(value, 0, "coins");
        uint totalPlots = GetU32(value, 0, "total_plots");
        uint ready = GetU32(value, 0, "ready_to_harvest");
        uint growing = GetU32(value, 0, "growing_crops");
        uint totalSeeds = GetU32(value, 0, "total_seeds");
        uint totalCrops = GetU32(value, 0, "total_crops");
        uint nextPlotPrice = GetU32(value, 0, "next_plot_price");
        uint manualRotateCost = GetU32(value, 0, "manual_rotate_cost");
        uint cropCatalogSize = GetU32(value, 0, "crop_catalog_size");
        double marketTrend = GetF64(value, 0, "market_trend");
        ulong nextRotTick = GetU64(value, 0, "next_market_rotation_tick");

        var plots = new List<PlotView>();
        if (TryGetField(value, 0, "plots", out uint plotsIdx))
        {
            foreach (uint pNode in value.Nodes[(int)plotsIdx].AsSequence())
            {
                uint index = GetU32(value, pNode, "index");
                bool isEmpty = GetBool(value, pNode, "is_empty");
                bool isReady = GetBool(value, pNode, "is_ready");
                if (isEmpty)
                {
                    plots.Add(new PlotView(index, true, false, null, null, 0, 0, 0));
                }
                else
                {
                    plots.Add(new PlotView(
                        index,
                        false,
                        isReady,
                        GetStr(value, pNode, "crop_id"),
                        GetStr(value, pNode, "icon") ?? "🌱",
                        GetU64(value, pNode, "planted_at"),
                        GetU64(value, pNode, "ready_at"),
                        GetU64(value, pNode, "grow_time")));
                }
            }
        }

        var seeds = new List<SeedStackView>();
        if (TryGetField(value, 0, "seeds", out uint seedsIdx))
        {
            foreach (uint sNode in value.Nodes[(int)seedsIdx].AsSequence())
            {
                seeds.Add(new SeedStackView(
                    GetStr(value, sNode, "id") ?? "",
                    GetStr(value, sNode, "icon") ?? "🌱",
                    GetU32(value, sNode, "amount")));
            }
        }

        var crops = new List<CropStackView>();
        if (TryGetField(value, 0, "crops", out uint cropsIdx))
        {
            foreach (uint cNode in value.Nodes[(int)cropsIdx].AsSequence())
            {
                crops.Add(new CropStackView(
                    GetStr(value, cNode, "id") ?? "",
                    GetStr(value, cNode, "icon") ?? "🌾",
                    GetU32(value, cNode, "amount"),
                    GetU32(value, cNode, "unit_sell_price")));
            }
        }

        var listings = new List<MarketListingView>();
        if (TryGetField(value, 0, "market_listings", out uint marketIdx))
        {
            foreach (uint mNode in value.Nodes[(int)marketIdx].AsSequence())
            {
                listings.Add(new MarketListingView(
                    GetStr(value, mNode, "id") ?? "",
                    GetStr(value, mNode, "icon") ?? "🌱",
                    GetU32(value, mNode, "base_buy_price"),
                    GetU32(value, mNode, "base_sell_price"),
                    GetU32(value, mNode, "buy_price"),
                    GetU32(value, mNode, "sell_price"),
                    GetU64(value, mNode, "grow_time"),
                    GetF64(value, mNode, "modifier")));
            }
        }

        return new FarmView(
            tick,
            coins,
            totalPlots,
            ready,
            growing,
            totalSeeds,
            totalCrops,
            nextPlotPrice,
            manualRotateCost,
            cropCatalogSize,
            marketTrend,
            nextRotTick,
            plots,
            seeds,
            crops,
            listings);
    }

    public static bool TryGetField(StructuredValue arena, uint mapNodeIdx, string key, out uint valueNodeIdx)
    {
        if (mapNodeIdx < (uint)arena.Nodes.Count && arena.Nodes[(int)mapNodeIdx].Kind == ValueNodeKind.Mapping)
        {
            foreach (FieldEntry entry in arena.Nodes[(int)mapNodeIdx].AsMapping())
            {
                if (string.Equals(entry.Key, key, StringComparison.Ordinal))
                {
                    valueNodeIdx = entry.NodeIndex;
                    return true;
                }
            }
        }

        valueNodeIdx = 0;
        return false;
    }

    public static string? GetStr(StructuredValue arena, uint mapIdx, string key) =>
        TryGetField(arena, mapIdx, key, out uint idx) &&
        arena.Nodes[(int)idx].Kind == ValueNodeKind.Scalar &&
        arena.Nodes[(int)idx].AsScalar().Kind == ScalarKind.StrVal
            ? arena.Nodes[(int)idx].AsScalar().AsStr()
            : null;

    public static uint GetU32(StructuredValue arena, uint mapIdx, string key) =>
        TryGetField(arena, mapIdx, key, out uint idx) &&
        arena.Nodes[(int)idx].Kind == ValueNodeKind.Scalar &&
        arena.Nodes[(int)idx].AsScalar().Kind == ScalarKind.U32Val
            ? arena.Nodes[(int)idx].AsScalar().AsU32()
            : 0;

    public static ulong GetU64(StructuredValue arena, uint mapIdx, string key) =>
        TryGetField(arena, mapIdx, key, out uint idx) &&
        arena.Nodes[(int)idx].Kind == ValueNodeKind.Scalar &&
        arena.Nodes[(int)idx].AsScalar().Kind == ScalarKind.U64Val
            ? arena.Nodes[(int)idx].AsScalar().AsU64()
            : 0;

    public static double GetF64(StructuredValue arena, uint mapIdx, string key) =>
        TryGetField(arena, mapIdx, key, out uint idx) &&
        arena.Nodes[(int)idx].Kind == ValueNodeKind.Scalar &&
        arena.Nodes[(int)idx].AsScalar().Kind == ScalarKind.F64Val
            ? arena.Nodes[(int)idx].AsScalar().AsF64()
            : 0.0;

    public static bool GetBool(StructuredValue arena, uint mapIdx, string key) =>
        TryGetField(arena, mapIdx, key, out uint idx) &&
        arena.Nodes[(int)idx].Kind == ValueNodeKind.Scalar &&
        arena.Nodes[(int)idx].AsScalar().Kind == ScalarKind.BoolVal &&
        arena.Nodes[(int)idx].AsScalar().AsBool();
}
