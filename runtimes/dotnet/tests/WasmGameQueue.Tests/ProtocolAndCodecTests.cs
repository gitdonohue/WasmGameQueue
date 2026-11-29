using WasmGameQueue.Protocol;
using Xunit;

namespace WasmGameQueue.Tests;

public sealed class ProtocolAndCodecTests
{
    [Fact]
    public void StructuredValueBuilder_SortsMapKeysInUtf8Order_AndValidatesDag()
    {
        StructuredValue val = StructuredValueBuilder.Map(
            ("zeta", StructuredValueBuilder.S32(42)),
            ("alpha", StructuredValueBuilder.Sequence(
                StructuredValueBuilder.Str("fireball"),
                StructuredValueBuilder.Tagged("crit", StructuredValueBuilder.Bool(true)))),
            ("beta", StructuredValueBuilder.Bytes([1, 2, 3, 4]))
        ).Build();

        val.ValidateCanonical();

        ReadOnlySpan<FieldEntry> rootEntries = val.Nodes[0].AsMapping();
        Assert.Equal("alpha", rootEntries[0].Key);
        Assert.Equal("beta", rootEntries[1].Key);
        Assert.Equal("zeta", rootEntries[2].Key);
    }

    [Fact]
    public void StructuredValue_RejectsCyclesBackwardRefsDuplicatesAndOrphans()
    {
        // Self-cycle (0 -> 0)
        Assert.Throws<StructuredValueValidationException>(() =>
            new StructuredValue([ValueNode.Sequence([0])]));

        // Unsorted map keys
        Assert.Throws<StructuredValueValidationException>(() =>
            new StructuredValue([
                ValueNode.Mapping([new FieldEntry("b", 1), new FieldEntry("a", 2)]),
                ValueNode.Scalar(ScalarValue.S32(1)),
                ValueNode.Scalar(ScalarValue.S32(2)),
            ]));

        // Aliased child node (both sequence slots point to node 1)
        Assert.Throws<StructuredValueValidationException>(() =>
            new StructuredValue([
                ValueNode.Sequence([1, 1]),
                ValueNode.Scalar(ScalarValue.S32(9)),
            ]));

        // Unreferenced orphan node at index 1
        Assert.Throws<StructuredValueValidationException>(() =>
            new StructuredValue([
                ValueNode.Scalar(ScalarValue.S32(1)),
                ValueNode.Scalar(ScalarValue.S32(2)),
            ]));
    }

    [Fact]
    public void CanonicalHasher_NormalizesAllNaNPayloads_WhilePreservingSignedZero()
    {
        float nanA = BitConverter.UInt32BitsToSingle(0x7fc0_0001u);
        float nanB = BitConverter.UInt32BitsToSingle(0xffcabcdeu); // negative NaN with payload
        double nanD1 = BitConverter.UInt64BitsToDouble(0x7ff8_0000_0000_0099UL);
        double nanD2 = BitConverter.UInt64BitsToDouble(0xfff8_dead_beef_cafeUL);

        StructuredValue v1 = StructuredValueBuilder.Sequence(
            StructuredValueBuilder.F32(nanA),
            StructuredValueBuilder.F64(nanD1)).Build();

        StructuredValue v2 = StructuredValueBuilder.Sequence(
            StructuredValueBuilder.F32(nanB),
            StructuredValueBuilder.F64(nanD2)).Build();

        Assert.Equal(CanonicalHasher.HashStructuredValue(v1), CanonicalHasher.HashStructuredValue(v2));

        // -0.0 and +0.0 must hash distinctly per architecture §6.4
        StructuredValue posZero = StructuredValue.FromScalar(ScalarValue.F64(+0.0));
        StructuredValue negZero = StructuredValue.FromScalar(ScalarValue.F64(-0.0));
        Assert.NotEqual(CanonicalHasher.HashStructuredValue(posZero), CanonicalHasher.HashStructuredValue(negZero));
    }

    [Fact]
    public void WireCodec_RoundTripsCommandResponseAndSnapshotStreams_AndDetectsTampering()
    {
        byte[] fakeWasm = [0x00, 0x61, 0x73, 0x6d, 0x0d, 0x00, 0x01, 0x00];
        Sha256Digest wasmDigest = CanonicalHasher.HashWasmBytes(fakeWasm);

        StructuredValue itemData = StructuredValueBuilder.Map(
            ("sword_atk", StructuredValueBuilder.S32(25))).Build();
        Sha256Digest dataDigest = CanonicalHasher.HashStructuredValue(itemData);

        CommandEnvelope[] commands =
        [
            new(0, 0, new InitSessionCommand("sess-01", 123456UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(wasmDigest)),
            new(2, 10, new LoadStaticDataCommand("items", new SemVer(1, 0, 0), dataDigest, DataLoadMode.ReplaceAll)),
            new(3, 500, new DomainQueueCommand("player-1", "craft.sword", StructuredValueBuilder.Map(("qty", StructuredValueBuilder.U32(1))).Build())),
            new(4, 1500, new AdvanceClockCommand()),
            new(5, 1500, new CreateSnapshotCommand()),
        ];

        BundledArtifact[] artifacts =
        [
            new(BundledArtifactKind.WasmComponent, wasmDigest, fakeWasm),
            new(BundledArtifactKind.StaticDataValue, dataDigest, WireCodec.EncodeStructuredValuePayload(itemData)),
        ];

        byte[] encodedQueue = WireCodec.EncodeCommandQueue(commands, artifacts);
        DecodedCommandQueue decodedQueue = WireCodec.DecodeCommandQueue(encodedQueue);

        Assert.Equal(2, decodedQueue.BundledArtifacts.Count);
        Assert.Equal(commands.Length, decodedQueue.Commands.Count);
        for (int i = 0; i < commands.Length; i++)
        {
            Assert.Equal(
                CanonicalHasher.HashCommand(commands[i]),
                CanonicalHasher.HashCommand(decodedQueue.Commands[i]));
        }

        // Snapshot round-trip + tamper detection
        var guestSnap = new GuestStateSnapshot(
            new SemVer(1, 0, 0),
            Tick: 1500,
            EventSchedule.AfterTicks(300),
            Sha256Digest.Compute("guest-state"u8),
            itemData,
            new byte[] { 10, 20, 30 });

        StaticDataBindingEntry[] manifest =
        [
            new("items", new SemVer(1, 0, 0), DataLoadMode.ReplaceAll, dataDigest),
        ];

        Sha256Digest transcriptDigest = Sha256Digest.Compute("transcript"u8);
        Sha256Digest snapDigest = CanonicalHasher.ComputeSnapshotDigest(
            "sess-01",
            5,
            1500,
            1800,
            ExecutionProfile.Default,
            transcriptDigest,
            wasmDigest,
            new SemVer(1, 0, 0),
            manifest,
            guestSnap);

        var snapshot = new SnapshotEnvelope(
            "sess-01",
            5,
            1500,
            1800,
            ExecutionProfile.Default,
            transcriptDigest,
            wasmDigest,
            new SemVer(1, 0, 0),
            manifest,
            guestSnap,
            snapDigest);

        byte[] snapBytes = WireCodec.EncodeSnapshot(snapshot);
        SnapshotEnvelope decodedSnap = WireCodec.DecodeSnapshot(snapBytes);
        Assert.Equal(snapDigest, decodedSnap.SnapshotDigest);
        Assert.Equal(1800UL, decodedSnap.NextEventTick);

        // Flip 1 bit in payload -> must reject tampered snapshot
        snapBytes[20] ^= 0x01;
        Assert.Throws<WireFormatException>(() => WireCodec.DecodeSnapshot(snapBytes));
    }
}
