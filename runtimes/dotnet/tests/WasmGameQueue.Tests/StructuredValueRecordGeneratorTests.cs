using WasmGameQueue.Protocol;
using Xunit;

namespace WasmGameQueue.Tests;

[StructuredValueRecord]
public sealed partial record GeneratedItem(string Id, uint Amount);

[StructuredValueRecord]
public sealed partial record GeneratedInner(double Ratio);

[StructuredValueRecord]
public sealed partial record GeneratedView(
    ulong NextRotationTick,
    int TrendPercent,
    long Balance,
    bool IsActive,
    string Title,
    string? Subtitle,
    [StructuredField("ttl")] ulong TimeToLiveTicks,
    GeneratedInner Inner,
    GeneratedInner? MissingInner,
    IReadOnlyList<GeneratedItem> Items);

public sealed class StructuredValueRecordGeneratorTests
{
    [Fact]
    public void GeneratedDecoder_ReadsSnakeCaseKeys_Overrides_NestedRecords_AndSequences()
    {
        StructuredValue value = StructuredValueBuilder.Map(
            ("balance", StructuredValueBuilder.S64(-7)),
            ("inner", StructuredValueBuilder.Map(("ratio", StructuredValueBuilder.F64(0.25)))),
            ("is_active", StructuredValueBuilder.Bool(true)),
            ("items", StructuredValueBuilder.Sequence(
                StructuredValueBuilder.Map(("amount", StructuredValueBuilder.U32(3)), ("id", StructuredValueBuilder.Str("wheat"))),
                StructuredValueBuilder.Map(("amount", StructuredValueBuilder.U32(1)), ("id", StructuredValueBuilder.Str("corn"))))),
            ("next_rotation_tick", StructuredValueBuilder.U64(14_400)),
            ("title", StructuredValueBuilder.Str("Farm")),
            ("trend_percent", StructuredValueBuilder.S32(-12)),
            ("ttl", StructuredValueBuilder.U64(60))).Build();

        GeneratedView view = GeneratedView.FromStructuredValue(value);

        Assert.Equal(14_400UL, view.NextRotationTick);
        Assert.Equal(-12, view.TrendPercent);
        Assert.Equal(-7L, view.Balance);
        Assert.True(view.IsActive);
        Assert.Equal("Farm", view.Title);
        Assert.Null(view.Subtitle);
        Assert.Equal(60UL, view.TimeToLiveTicks);
        Assert.Equal(0.25, view.Inner.Ratio);
        Assert.Null(view.MissingInner);
        Assert.Equal([new GeneratedItem("wheat", 3), new GeneratedItem("corn", 1)], view.Items);
    }

    [Fact]
    public void GeneratedDecoder_OnEmptyValue_YieldsDefaults()
    {
        GeneratedView view = GeneratedView.FromStructuredValue(StructuredValue.Empty);

        Assert.Equal(string.Empty, view.Title);
        Assert.Null(view.Subtitle);
        Assert.Equal(0.0, view.Inner.Ratio);
        Assert.Empty(view.Items);
    }

    [Fact]
    public void GeneratedEncoder_MatchesHandBuiltCanonicalValue_AndRoundTrips()
    {
        var view = new GeneratedView(
            NextRotationTick: 14_400,
            TrendPercent: -12,
            Balance: -7,
            IsActive: true,
            Title: "Farm",
            Subtitle: "Sub",
            TimeToLiveTicks: 60,
            Inner: new GeneratedInner(0.25),
            MissingInner: null,
            Items: [new GeneratedItem("wheat", 3), new GeneratedItem("corn", 1)]);

        StructuredValue expected = StructuredValueBuilder.Map(
            ("balance", StructuredValueBuilder.S64(-7)),
            ("inner", StructuredValueBuilder.Map(("ratio", StructuredValueBuilder.F64(0.25)))),
            ("is_active", StructuredValueBuilder.Bool(true)),
            ("items", StructuredValueBuilder.Sequence(
                StructuredValueBuilder.Map(("amount", StructuredValueBuilder.U32(3)), ("id", StructuredValueBuilder.Str("wheat"))),
                StructuredValueBuilder.Map(("amount", StructuredValueBuilder.U32(1)), ("id", StructuredValueBuilder.Str("corn"))))),
            ("next_rotation_tick", StructuredValueBuilder.U64(14_400)),
            ("subtitle", StructuredValueBuilder.Str("Sub")),
            ("title", StructuredValueBuilder.Str("Farm")),
            ("trend_percent", StructuredValueBuilder.S32(-12)),
            ("ttl", StructuredValueBuilder.U64(60))).Build();

        StructuredValue encoded = view.ToStructuredValue();

        Assert.Equal(WireCodec.EncodeStructuredValuePayload(expected), WireCodec.EncodeStructuredValuePayload(encoded));

        GeneratedView decoded = GeneratedView.FromStructuredValue(encoded);
        Assert.Equal(view.Subtitle, decoded.Subtitle);
        Assert.Null(decoded.MissingInner);
        Assert.Equal(view.Items, decoded.Items);
        Assert.Equal(view with { Items = decoded.Items }, decoded);
    }
}
