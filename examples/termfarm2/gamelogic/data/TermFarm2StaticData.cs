using WasmGameQueue.Protocol;

namespace TermFarm2.Data;

public sealed record CropDefinition(
    string Id,
    string Icon,
    ulong GrowTimeSeconds,
    uint BaseBuyPrice,
    uint BaseSellPrice);

public sealed record EconomyDefinition(
    uint StartingCoins,
    uint InitialPlots,
    double BasePlotPrice,
    double PlotPriceGrowth,
    ulong MarketRotationTicks,
    uint MarketMaxItems,
    uint ManualRotateCost,
    double MinModifier,
    double MaxModifier);

public sealed record BuiltDataPack(
    string Id,
    string Title,
    string Icon,
    string AppliedMessage,
    string Namespace,
    SemVer SchemaVersion,
    DataLoadMode Mode,
    string RelativeFile,
    byte[] EncodedPayloadBytes,
    Sha256Digest Digest);

/// <summary>
/// Authoritative C# game balance data matching <c>indium114/termfarm</c>
/// (<c>crops.rs</c>, <c>market.rs</c>, <c>plot_pricing.rs</c>, <c>init_cmd.rs</c>).
/// Produces canonical <c>WGQ-VAL</c> packs bit-identical to the Rust <c>termfarm-data</c> crate.
/// </summary>
public static class TermFarm2StaticData
{
    public const string GameId = "termfarm2";
    public const string CropsNamespace = "termfarm.crops";
    public const string EconomyNamespace = "termfarm.economy";

    public static IReadOnlyList<CropDefinition> BaseCrops { get; } =
    [
        new("wheat",      "🌾", 60 * 5,  5,  8),
        new("carrot",     "🥕", 60 * 8,  8,  13),
        new("corn",       "🌽", 60 * 7,  9,  11),
        new("potato",     "🥔", 60 * 9,  3,  4),
        new("tomato",     "🍅", 60 * 7,  11, 15),
        new("strawberry", "🍓", 60 * 12, 20, 30),
        new("grape",      "🍇", 60 * 15, 23, 25),
        new("watermelon", "🍉", 60 * 20, 30, 35),
        new("broccoli",   "🥦", 60 * 8,  4,  7),
        new("avocado",    "🥑", 60 * 5,  6,  9),
        new("mango",      "🥭", 60 * 15, 14, 20),
        new("cantaloupe", "🍈", 60 * 20, 15, 25),
        new("lemon",      "🍋", 60 * 8,  10, 12),
    ];

    public static EconomyDefinition BaseEconomy { get; } = new(
        StartingCoins: 150,
        InitialPlots: 3,
        BasePlotPrice: 100.0,
        PlotPriceGrowth: 1.5,
        MarketRotationTicks: 4 * 60 * 60,
        MarketMaxItems: 3,
        ManualRotateCost: 350,
        MinModifier: 0.7,
        MaxModifier: 1.3);

    public static IReadOnlyList<CropDefinition> HarvestFestivalOverlayCrops { get; } =
    [
        new("pumpkin",    "🎃", 60 * 6,  12, 28),
        new("strawberry", "🍓", 60 * 10, 20, 42),
        new("watermelon", "🍉", 60 * 15, 30, 52),
        new("cantaloupe", "🍈", 60 * 15, 15, 38),
    ];

    public static StructuredValue BuildCropsValue(IEnumerable<CropDefinition> crops)
    {
        StructuredValueBuilder.ValueTree[] items = crops
            .Select(c => StructuredValueBuilder.Map(
                ("base_buy_price", StructuredValueBuilder.U32(c.BaseBuyPrice)),
                ("base_sell_price", StructuredValueBuilder.U32(c.BaseSellPrice)),
                ("grow_time", StructuredValueBuilder.U64(c.GrowTimeSeconds)),
                ("icon", StructuredValueBuilder.Str(c.Icon)),
                ("id", StructuredValueBuilder.Str(c.Id))))
            .ToArray();

        return StructuredValueBuilder.Map(
            ("crops", StructuredValueBuilder.Sequence(items))
        ).Build();
    }

    public static StructuredValue BuildEconomyValue(EconomyDefinition econ) =>
        StructuredValueBuilder.Map(
            ("base_plot_price", StructuredValueBuilder.F64(econ.BasePlotPrice)),
            ("initial_plots", StructuredValueBuilder.U32(econ.InitialPlots)),
            ("manual_rotate_cost", StructuredValueBuilder.U32(econ.ManualRotateCost)),
            ("market_max_items", StructuredValueBuilder.U32(econ.MarketMaxItems)),
            ("market_rotation_ticks", StructuredValueBuilder.U64(econ.MarketRotationTicks)),
            ("max_modifier", StructuredValueBuilder.F64(econ.MaxModifier)),
            ("min_modifier", StructuredValueBuilder.F64(econ.MinModifier)),
            ("plot_price_growth", StructuredValueBuilder.F64(econ.PlotPriceGrowth)),
            ("starting_coins", StructuredValueBuilder.U32(econ.StartingCoins))
        ).Build();

    public static IReadOnlyList<BuiltDataPack> BuildBootstrapPacks()
    {
        StructuredValue econ = BuildEconomyValue(BaseEconomy);
        StructuredValue crops = BuildCropsValue(BaseCrops);

        return
        [
            EncodePack(
                "economy-base",
                "Base Economy",
                "🪙",
                "Base economy parameters loaded.",
                EconomyNamespace,
                new SemVer(1, 0, 0),
                DataLoadMode.ReplaceAll,
                "data/termfarm.economy.v1.0.0.wgqv",
                econ),
            EncodePack(
                "crops-base",
                "Base Crops Catalog",
                "🌾",
                "Base crops catalog loaded.",
                CropsNamespace,
                new SemVer(1, 0, 0),
                DataLoadMode.ReplaceAll,
                "data/termfarm.crops.v1.0.0.wgqv",
                crops),
        ];
    }

    public static IReadOnlyList<BuiltDataPack> BuildLiveOpsOverlays()
    {
        StructuredValue festival = BuildCropsValue(HarvestFestivalOverlayCrops);
        return
        [
            EncodePack(
                "harvest-festival",
                "Harvest Festival",
                "🎃",
                "Live-Ops Static Data Overlay applied: 🎃 Pumpkin added & berry/melon sell prices boosted!",
                CropsNamespace,
                new SemVer(1, 1, 0),
                DataLoadMode.Overlay,
                "data/termfarm.crops.harvest_festival.v1.1.0.wgqv",
                festival),
        ];
    }

    private static BuiltDataPack EncodePack(
        string id,
        string title,
        string icon,
        string appliedMessage,
        string @namespace,
        SemVer version,
        DataLoadMode mode,
        string relativeFile,
        StructuredValue value)
    {
        byte[] bytes = WireCodec.EncodeStructuredValuePayload(value);
        Sha256Digest digest = CanonicalHasher.HashStructuredValue(value);
        return new BuiltDataPack(
            id,
            title,
            icon,
            appliedMessage,
            @namespace,
            version,
            mode,
            relativeFile,
            bytes,
            digest);
    }
}
