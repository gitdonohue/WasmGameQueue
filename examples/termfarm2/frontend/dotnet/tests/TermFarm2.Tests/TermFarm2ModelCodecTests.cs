using WasmGameQueue.Protocol;
using Xunit;

namespace TermFarm2.Tests;

public sealed class TermFarm2ModelCodecTests
{
    private static readonly byte[] WheatBytes =
    [
        0x01,                         // presence: icon
        0x05, (byte)'w', (byte)'h', (byte)'e', (byte)'a', (byte)'t',
        0x04, 0xF0, 0x9F, 0x8C, 0xBE, // icon
        0xAC, 0x02,                   // grow_time = 300
        0x05,                         // base_buy_price
        0x08,                         // base_sell_price
    ];

    private static StructuredValue Blob(byte[] bytes) =>
        StructuredValue.FromScalar(ScalarValue.Bytes(bytes));

    [Fact]
    public void Record_EncodesAsTightlyPackedFieldsInOneBytesNode()
    {
        StructuredValue value = new CropDef("wheat", "🌾", 300, 5, 8).ToStructuredValue();

        Assert.Single(value.Nodes);
        Assert.Equal(ScalarKind.BytesVal, value.Nodes[0].AsScalar().Kind);
        Assert.Equal(WheatBytes, value.Nodes[0].AsScalar().AsBytes().ToArray());
    }

    [Fact]
    public void Record_RoundTripsNestedListsOptionsAndSignedValues()
    {
        var view = new FarmView(
            Tick: 99, Coins: 150, TotalPlots: 3, ReadyToHarvest: 1, GrowingCrops: 2, TotalSeeds: 3, TotalCrops: 4,
            TotalBarnValue: 5, NextPlotPrice: 6, PlotPriceGrowth: 1.5, CanBuyPlot: true, ManualRotateCost: 350,
            CanRotateMarket: false, CropCatalogSize: 13, MarketTrend: -0.25, MarketTrendPercent: -25,
            MarketRotationTicks: 14_400, NextMarketRotationTick: 14_499, ActionMessage: "ok",
            Plots:
            [
                new PlotView(0, false, true, "wheat", "🌾", 1, 301, 300),
                new PlotView(1, true, false, null, null, null, null, null),
            ],
            Seeds: [new SeedStackView("wheat", "🌾", 2)],
            Crops: [],
            MarketListings: [new MarketListingView("wheat", "🌾", 5, 8, 6, 9, 300, 1.1, -3, int.MinValue, true)]);

        Assert.True(FarmView.TryDecode(view.ToStructuredValue(), out FarmView decoded, out ModelError error), error.Message);
        Assert.Equal(view.ToStructuredValue(), decoded.ToStructuredValue());
        Assert.Equal(view.Plots, decoded.Plots);
        Assert.Equal(-25, decoded.MarketTrendPercent);
        Assert.Equal(int.MinValue, decoded.MarketListings[0].TrendPercent);
        Assert.Equal(-0.25, decoded.MarketTrend);
    }

    [Fact]
    public void RecordWithOnlyOptionalFields_IsSentAsTheEmptyValueWhenNothingIsSet()
    {
        Assert.True(new FarmHarvest((uint?)null).ToStructuredValue().IsEmpty);
        Assert.True(FarmHarvest.TryDecode(StructuredValue.Empty, out FarmHarvest empty, out _));
        Assert.Null(empty.PlotIndex);

        StructuredValue withIndex = new FarmHarvest(7u).ToStructuredValue();
        Assert.False(withIndex.IsEmpty);
        Assert.True(FarmHarvest.TryDecode(withIndex, out FarmHarvest decoded, out _));
        Assert.Equal(7u, decoded.PlotIndex);
    }

    [Fact]
    public void Variant_PayloadRoundTripsThroughTheKindString()
    {
        Command command = new Command.MarketBuy(new MarketBuy("wheat", 3));

        Assert.Equal("market.buy", command.Kind);
        Assert.True(Command.TryDecode(command.Kind, command.ToPayload(), out Command decoded, out _));
        Assert.Equal(command, decoded);
        Assert.True(Command.TryDecode("farm.inspect", StructuredValue.Empty, out Command inspect, out _));
        Assert.IsType<Command.FarmInspect>(inspect);
        Assert.False(Command.TryDecode("nope.nope", StructuredValue.Empty, out _, out ModelError unknown));
        Assert.True(unknown.UnknownKind);
    }

    [Fact]
    public void Decoding_RejectsMalformedBytes()
    {
        Assert.True(CropDef.TryDecode(Blob(WheatBytes), out _, out _));

        // Truncated, trailing bytes, a non-minimal varint, invalid UTF-8 and an out-of-range u32.
        Assert.False(CropDef.TryDecode(Blob(WheatBytes[..^1]), out _, out _));
        Assert.False(CropDef.TryDecode(Blob([.. WheatBytes, 0x00]), out _, out ModelError trailing));
        Assert.Contains("binary encoding", trailing.Message);

        byte[] nonMinimal = [.. WheatBytes];
        nonMinimal[^1] = 0x88;
        Assert.False(CropDef.TryDecode(Blob([.. nonMinimal, 0x00]), out _, out _));

        byte[] badUtf8 = [.. WheatBytes];
        badUtf8[8] = 0xFF;
        Assert.False(CropDef.TryDecode(Blob(badUtf8), out _, out _));

        byte[] u32Overflow = [.. WheatBytes[..^2], 0xFF, 0xFF, 0xFF, 0xFF, 0x1F, 0x08];
        Assert.False(CropDef.TryDecode(Blob(u32Overflow), out _, out ModelError overflow));
        Assert.Contains("base_buy_price", overflow.Message);

        // Anything that is not a single bytes node.
        Assert.False(CropDef.TryDecode(StructuredValue.FromScalar(ScalarValue.U32(1)), out _, out _));
    }
}
