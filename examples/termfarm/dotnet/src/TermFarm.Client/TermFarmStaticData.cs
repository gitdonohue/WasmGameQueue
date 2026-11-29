using WasmGameQueue.Protocol;

namespace TermFarm.Client;

/// <summary>
/// Builds the canonical <c>StructuredValue</c> static data packs matching
/// <c>https://github.com/indium114/termfarm</c> (<c>crops.rs</c>, <c>market.rs</c>, <c>plot_pricing.rs</c>, <c>init_cmd.rs</c>).
/// </summary>
public static class TermFarmStaticData
{
    public const string CropsNamespace = "termfarm.crops";
    public const string EconomyNamespace = "termfarm.economy";

    public sealed record CropDefinition(
        string Id,
        string Icon,
        ulong GrowTimeSeconds,
        uint BaseBuyPrice,
        uint BaseSellPrice);

    /// <summary>
    /// Exact 13 crops from <c>indium114/termfarm/src/crops.rs</c>.
    /// </summary>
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

    /// <summary>
    /// Live-ops seasonal overlay pack (<c>DataLoadMode.Overlay</c>) demonstrating GaaS
    /// balance updates without recompiling the WASM game logic component.
    /// </summary>
    public static IReadOnlyList<CropDefinition> HarvestFestivalOverlayCrops { get; } =
    [
        new("pumpkin",    "🎃", 60 * 6,  12, 28),
        new("strawberry", "🍓", 60 * 10, 20, 42),
        new("watermelon", "🍉", 60 * 15, 30, 52),
        new("cantaloupe", "🍈", 60 * 15, 15, 38),
    ];

    public static StructuredValue BuildCropsPack(IEnumerable<CropDefinition> crops)
    {
        StructuredValueBuilder.ValueTree[] cropRecords = crops
            .Select(c => StructuredValueBuilder.Map(
                ("base_buy_price", StructuredValueBuilder.U32(c.BaseBuyPrice)),
                ("base_sell_price", StructuredValueBuilder.U32(c.BaseSellPrice)),
                ("grow_time", StructuredValueBuilder.U64(c.GrowTimeSeconds)),
                ("icon", StructuredValueBuilder.Str(c.Icon)),
                ("id", StructuredValueBuilder.Str(c.Id))))
            .ToArray();

        return StructuredValueBuilder.Map(
            ("crops", StructuredValueBuilder.Sequence(cropRecords))
        ).Build();
    }

    public static StructuredValue BuildDefaultCropsPack() => BuildCropsPack(BaseCrops);

    public static StructuredValue BuildHarvestFestivalOverlayPack() => BuildCropsPack(HarvestFestivalOverlayCrops);

    /// <summary>
    /// Exact default economy parameters from <c>indium114/termfarm</c>.
    /// </summary>
    public static StructuredValue BuildDefaultEconomyPack() =>
        StructuredValueBuilder.Map(
            ("base_plot_price", StructuredValueBuilder.F64(100.0)),
            ("initial_plots", StructuredValueBuilder.U32(3)),
            ("manual_rotate_cost", StructuredValueBuilder.U32(350)),
            ("market_max_items", StructuredValueBuilder.U32(3)),
            ("market_rotation_ticks", StructuredValueBuilder.U64(4 * 60 * 60)),
            ("max_modifier", StructuredValueBuilder.F64(1.3)),
            ("min_modifier", StructuredValueBuilder.F64(0.7)),
            ("plot_price_growth", StructuredValueBuilder.F64(1.5)),
            ("starting_coins", StructuredValueBuilder.U32(150))
        ).Build();
}
