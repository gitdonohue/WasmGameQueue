using System.Buffers.Binary;
using System.Text;

namespace WasmGameQueue.Protocol;

/// <summary>
/// Exception thrown when decoding malformed <c>WGQI</c>, <c>WGQO</c>, or <c>WGQS</c> binary streams.
/// </summary>
public sealed class WireFormatException(string message) : Exception(message);

/// <summary>
/// Little-endian cursor over a <see cref="ReadOnlySpan{T}"/> with bounds checking and UTF-8 validation.
/// </summary>
public ref struct DeterministicBinaryReader
{
    private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    private ReadOnlySpan<byte> _span;

    public DeterministicBinaryReader(ReadOnlySpan<byte> span) => _span = span;

    public int Remaining => _span.Length;

    public ReadOnlySpan<byte> ReadRawBytes(int count)
    {
        if (count < 0 || _span.Length < count)
        {
            throw new WireFormatException($"Unexpected end of stream reading {count} bytes (remaining {_span.Length}).");
        }

        ReadOnlySpan<byte> slice = _span[..count];
        _span = _span[count..];
        return slice;
    }

    public byte ReadByte() => ReadRawBytes(1)[0];

    public bool ReadBool() => ReadByte() switch
    {
        0 => false,
        1 => true,
        byte invalid => throw new WireFormatException($"Invalid boolean byte 0x{invalid:X2}."),
    };

    public ushort ReadU16() => BinaryPrimitives.ReadUInt16LittleEndian(ReadRawBytes(2));
    public int ReadS32() => BinaryPrimitives.ReadInt32LittleEndian(ReadRawBytes(4));
    public uint ReadU32() => BinaryPrimitives.ReadUInt32LittleEndian(ReadRawBytes(4));
    public long ReadS64() => BinaryPrimitives.ReadInt64LittleEndian(ReadRawBytes(8));
    public ulong ReadU64() => BinaryPrimitives.ReadUInt64LittleEndian(ReadRawBytes(8));

    public float ReadCanonicalF32()
    {
        uint bits = ReadU32();
        float f = BitConverter.UInt32BitsToSingle(bits);
        return ScalarValue.CanonicalizeF32(f);
    }

    public double ReadCanonicalF64()
    {
        ulong bits = ReadU64();
        double d = BitConverter.UInt64BitsToDouble(bits);
        return ScalarValue.CanonicalizeF64(d);
    }

    public byte[] ReadLengthPrefixedBytes(int maxBytes = 64 * 1024 * 1024)
    {
        uint len = ReadU32();
        if (len > (uint)maxBytes)
        {
            throw new WireFormatException($"Byte slice length {len} exceeds limit {maxBytes}.");
        }
        return ReadRawBytes((int)len).ToArray();
    }

    public string ReadString(int maxBytes = 4 * 1024 * 1024)
    {
        uint len = ReadU32();
        if (len > (uint)maxBytes)
        {
            throw new WireFormatException($"String byte length {len} exceeds limit {maxBytes}.");
        }

        try
        {
            return StrictUtf8.GetString(ReadRawBytes((int)len));
        }
        catch (DecoderFallbackException ex)
        {
            throw new WireFormatException($"Invalid UTF-8 string bytes: {ex.Message}");
        }
    }

    public string? ReadOptionalString() => ReadBool() ? ReadString() : null;
    public ulong? ReadOptionalU64() => ReadBool() ? ReadU64() : null;

    public Sha256Digest ReadDigest() => Sha256Digest.FromBytes(ReadRawBytes(Sha256Digest.ByteLength));
    public Sha256Digest? ReadOptionalDigest() => ReadBool() ? ReadDigest() : null;

    public SemVer ReadSemVer() => new(ReadU32(), ReadU32(), ReadU32());

    public EventSchedule ReadEventSchedule() =>
        ReadBool() ? EventSchedule.AfterTicks(ReadU64()) : EventSchedule.NoneScheduled;

    public ExecutionProfile ReadExecutionProfile() => new()
    {
        MaxLinearMemoryPages = ReadU32(),
        MaxTableElements = ReadU32(),
        MaxValueArenaNodes = ReadU32(),
        MaxWasmStackBytes = ReadS32(),
        MaxZeroTickCascades = ReadU32(),
        MaxEventsPerAdvance = ReadU32(),
        FuelPerCall = ReadOptionalU64(),
        EnableSimd = ReadBool(),
    };

    public StructuredValue ReadStructuredValue(uint maxArenaNodes = 65_536)
    {
        uint count = ReadU32();
        if (count > maxArenaNodes)
        {
            throw new WireFormatException($"StructuredValue node count {count} exceeds limit {maxArenaNodes}.");
        }

        var nodes = new ValueNode[count];
        for (int i = 0; i < (int)count; i++)
        {
            var kind = (ValueNodeKind)ReadByte();
            nodes[i] = kind switch
            {
                ValueNodeKind.Scalar => ValueNode.Scalar(ReadScalar()),
                ValueNodeKind.Sequence => ReadSequenceNode(maxArenaNodes),
                ValueNodeKind.Mapping => ReadMappingNode(maxArenaNodes),
                ValueNodeKind.Tagged => ReadTaggedNode(),
                _ => throw new WireFormatException($"Unknown ValueNodeKind {(byte)kind}."),
            };
        }

        try
        {
            return new StructuredValue(nodes, maxArenaNodes, validate: true);
        }
        catch (StructuredValueValidationException ex)
        {
            throw new WireFormatException($"Non-canonical StructuredValue: {ex.Message}");
        }
    }

    private ScalarValue ReadScalar()
    {
        var kind = (ScalarKind)ReadByte();
        return kind switch
        {
            ScalarKind.NoneVal => ScalarValue.None(),
            ScalarKind.BoolVal => ScalarValue.Bool(ReadBool()),
            ScalarKind.S32Val => ScalarValue.S32(ReadS32()),
            ScalarKind.S64Val => ScalarValue.S64(ReadS64()),
            ScalarKind.U32Val => ScalarValue.U32(ReadU32()),
            ScalarKind.U64Val => ScalarValue.U64(ReadU64()),
            ScalarKind.F32Val => ScalarValue.F32(ReadCanonicalF32()),
            ScalarKind.F64Val => ScalarValue.F64(ReadCanonicalF64()),
            ScalarKind.StrVal => ScalarValue.Str(ReadString()),
            ScalarKind.BytesVal => ScalarValue.Bytes(ReadLengthPrefixedBytes()),
            _ => throw new WireFormatException($"Unknown ScalarKind {(byte)kind}."),
        };
    }

    private ValueNode ReadSequenceNode(uint maxItems)
    {
        uint len = ReadU32();
        if (len > maxItems) throw new WireFormatException($"Sequence length {len} exceeds {maxItems}.");
        var items = new uint[len];
        for (int i = 0; i < (int)len; i++)
        {
            items[i] = ReadU32();
        }
        return ValueNode.Sequence(items);
    }

    private ValueNode ReadMappingNode(uint maxItems)
    {
        uint len = ReadU32();
        if (len > maxItems) throw new WireFormatException($"Mapping length {len} exceeds {maxItems}.");
        var entries = new FieldEntry[len];
        for (int i = 0; i < (int)len; i++)
        {
            entries[i] = new FieldEntry(ReadString(), ReadU32());
        }
        return ValueNode.Mapping(entries);
    }

    private ValueNode ReadTaggedNode()
    {
        string tag = ReadString();
        uint? payloadIdx = ReadBool() ? ReadU32() : null;
        return ValueNode.Tagged(tag, payloadIdx);
    }

    public DomainEvent ReadDomainEvent(uint maxArenaNodes = 65_536) =>
        new(ReadString(), ReadStructuredValue(maxArenaNodes));

    public ComponentDescriptor ReadComponentDescriptor() =>
        new(ReadString(), ReadSemVer(), ReadSemVer());

    public GuestStateSnapshot ReadGuestStateSnapshot(uint maxArenaNodes = 65_536) =>
        new(
            ReadSemVer(),
            ReadU64(),
            ReadEventSchedule(),
            ReadDigest(),
            ReadStructuredValue(maxArenaNodes),
            ReadLengthPrefixedBytes());

    public CommandEnvelope ReadCommandEnvelope(uint maxArenaNodes = 65_536)
    {
        ulong sequence = ReadU64();
        ulong tick = ReadU64();
        var kind = (QueueCommandKind)ReadByte();

        QueueCommandPayload payload = kind switch
        {
            QueueCommandKind.InitSession => ReadInitSession(),
            QueueCommandKind.LoadLogic => new LoadLogicCommand(ReadDigest()),
            QueueCommandKind.LoadStaticData => new LoadStaticDataCommand(
                ReadString(),
                ReadSemVer(),
                ReadDigest(),
                ReadDataLoadMode()),
            QueueCommandKind.RemoveStaticData => new RemoveStaticDataCommand(ReadString()),
            QueueCommandKind.DomainCommand => new DomainQueueCommand(
                ReadOptionalString(),
                ReadString(),
                ReadStructuredValue(maxArenaNodes)),
            QueueCommandKind.AdvanceClock => new AdvanceClockCommand(),
            QueueCommandKind.UpgradeLogic => new UpgradeLogicCommand(
                ReadDigest(),
                ReadStructuredValue(maxArenaNodes)),
            QueueCommandKind.CreateSnapshot => new CreateSnapshotCommand(),
            QueueCommandKind.RestoreSnapshot => new RestoreSnapshotCommand(ReadDigest()),
            QueueCommandKind.AssertStateHash => new AssertStateHashCommand(ReadDigest()),
            _ => throw new WireFormatException($"Unknown QueueCommandKind {(byte)kind}."),
        };

        return new CommandEnvelope(sequence, tick, payload);
    }

    private InitSessionCommand ReadInitSession()
    {
        string sessionId = ReadString();
        ulong seed = ReadU64();
        ExecutionProfile profile = ReadExecutionProfile();
        StructuredValue initParams = ReadStructuredValue(profile.MaxValueArenaNodes);
        return new InitSessionCommand(sessionId, seed, profile, initParams);
    }

    private DataLoadMode ReadDataLoadMode() => ReadByte() switch
    {
        (byte)DataLoadMode.ReplaceAll => DataLoadMode.ReplaceAll,
        (byte)DataLoadMode.Overlay => DataLoadMode.Overlay,
        byte b => throw new WireFormatException($"Invalid DataLoadMode {b}."),
    };

    public ResponseEnvelope ReadResponseEnvelope(uint maxArenaNodes = 65_536)
    {
        ulong sequence = ReadU64();
        ulong tick = ReadU64();
        uint stepCount = ReadU32();
        var steps = new ScheduledEventStep[stepCount];
        for (int i = 0; i < (int)stepCount; i++)
        {
            ulong evTick = ReadU64();
            uint evCount = ReadU32();
            var evs = new DomainEvent[evCount];
            for (int j = 0; j < (int)evCount; j++)
            {
                evs[j] = ReadDomainEvent(maxArenaNodes);
            }
            steps[i] = new ScheduledEventStep(evTick, evs);
        }

        var status = (OutcomeStatus)ReadByte();
        var payloadKind = (ResponsePayloadKind)ReadByte();
        ResponsePayload payload = payloadKind switch
        {
            ResponsePayloadKind.ControlAck => new ControlAckPayload(
                (QueueCommandKind)ReadByte(),
                ReadBool() ? ReadComponentDescriptor() : null,
                ReadOptionalDigest()),
            ResponsePayloadKind.DomainApplied => ReadDomainApplied(maxArenaNodes),
            ResponsePayloadKind.DomainRejected => new DomainRejectedPayload(
                new DomainRejection(ReadString(), ReadString(), ReadStructuredValue(maxArenaNodes))),
            ResponsePayloadKind.LifecycleFault => new LifecycleFaultPayload(
                new LifecycleFailure(ReadString(), ReadString()),
                ReadU64()),
            ResponsePayloadKind.TrapFault => new TrapFaultPayload(
                (CanonicalTrapCode)ReadByte(),
                ReadU64()),
            _ => throw new WireFormatException($"Unknown ResponsePayloadKind {(byte)payloadKind}."),
        };

        ulong? nextEventTick = ReadOptionalU64();
        Sha256Digest? postStateDigest = ReadOptionalDigest();
        Sha256Digest transcriptDigest = ReadDigest();

        return new ResponseEnvelope(
            sequence,
            tick,
            steps,
            status,
            payload,
            nextEventTick,
            postStateDigest,
            transcriptDigest);
    }

    private DomainAppliedPayload ReadDomainApplied(uint maxArenaNodes)
    {
        StructuredValue resp = ReadStructuredValue(maxArenaNodes);
        uint evCount = ReadU32();
        var evs = new DomainEvent[evCount];
        for (int i = 0; i < (int)evCount; i++)
        {
            evs[i] = ReadDomainEvent(maxArenaNodes);
        }
        return new DomainAppliedPayload(resp, evs);
    }
}

/// <summary>
/// Decoded Input Command Queue (<c>WGQI</c>) stream, optionally carrying self-contained bundled artifacts.
/// </summary>
public sealed record DecodedCommandQueue(
    IReadOnlyList<BundledArtifact> BundledArtifacts,
    IReadOnlyList<CommandEnvelope> Commands);

/// <summary>
/// Canonical wire codecs for <c>WGQI</c>, <c>WGQO</c>, and <c>WGQS</c> streams.
/// </summary>
public static class WireCodec
{
    public const ushort SpecVersion = 1;

    private static ReadOnlySpan<byte> WgqiMagic => "WGQI"u8;
    private static ReadOnlySpan<byte> WgqoMagic => "WGQO"u8;
    private static ReadOnlySpan<byte> WgqsMagic => "WGQS"u8;

    public static byte[] EncodeCommandQueue(
        IReadOnlyList<CommandEnvelope> commands,
        IReadOnlyList<BundledArtifact>? bundledArtifacts = null)
    {
        ArgumentNullException.ThrowIfNull(commands);
        var writer = new DeterministicBinaryWriter(1024);
        writer.WriteRawBytes(WgqiMagic);
        writer.WriteU16(SpecVersion);

        IReadOnlyList<BundledArtifact> artifacts = bundledArtifacts ?? [];
        writer.WriteU32((uint)artifacts.Count);
        foreach (BundledArtifact artifact in artifacts)
        {
            writer.WriteByte((byte)artifact.Kind);
            writer.WriteDigest(artifact.Digest);
            writer.WriteLengthPrefixedBytes(artifact.PayloadBytes.Span);
        }

        writer.WriteU32((uint)commands.Count);
        foreach (CommandEnvelope cmd in commands)
        {
            var frameWriter = new DeterministicBinaryWriter(128);
            frameWriter.WriteCommandEnvelope(cmd);
            writer.WriteLengthPrefixedBytes(frameWriter.WrittenSpan);
        }

        return writer.ToArray();
    }

    public static DecodedCommandQueue DecodeCommandQueue(ReadOnlySpan<byte> data, uint maxArenaNodes = 65_536)
    {
        var reader = new DeterministicBinaryReader(data);
        VerifyHeader(ref reader, WgqiMagic, "WGQI");

        uint artifactCount = reader.ReadU32();
        var artifacts = new BundledArtifact[artifactCount];
        for (int i = 0; i < (int)artifactCount; i++)
        {
            var kind = (BundledArtifactKind)reader.ReadByte();
            Sha256Digest digest = reader.ReadDigest();
            byte[] bytes = reader.ReadLengthPrefixedBytes();
            artifacts[i] = new BundledArtifact(kind, digest, bytes);
        }

        uint cmdCount = reader.ReadU32();
        var commands = new CommandEnvelope[cmdCount];
        uint activeMaxNodes = maxArenaNodes;

        for (int i = 0; i < (int)cmdCount; i++)
        {
            byte[] frameBytes = reader.ReadLengthPrefixedBytes();
            var frameReader = new DeterministicBinaryReader(frameBytes);
            CommandEnvelope env = frameReader.ReadCommandEnvelope(activeMaxNodes);
            if (frameReader.Remaining != 0)
            {
                throw new WireFormatException($"Trailing {frameReader.Remaining} bytes in WGQI command frame {i}.");
            }
            if (env.Command is InitSessionCommand init)
            {
                activeMaxNodes = init.Profile.MaxValueArenaNodes;
            }
            commands[i] = env;
        }

        if (reader.Remaining != 0)
        {
            throw new WireFormatException($"Trailing {reader.Remaining} bytes after WGQI stream.");
        }

        return new DecodedCommandQueue(artifacts, commands);
    }

    public static byte[] EncodeResponseQueue(IReadOnlyList<ResponseEnvelope> responses)
    {
        ArgumentNullException.ThrowIfNull(responses);
        var writer = new DeterministicBinaryWriter(1024);
        writer.WriteRawBytes(WgqoMagic);
        writer.WriteU16(SpecVersion);
        writer.WriteU32((uint)responses.Count);

        foreach (ResponseEnvelope resp in responses)
        {
            var frameWriter = new DeterministicBinaryWriter(128);
            frameWriter.WriteResponseBodyWithoutTranscript(
                resp.Sequence,
                resp.LogicalTick,
                resp.ScheduledSteps,
                resp.Status,
                resp.Payload,
                resp.NextEventTick,
                resp.PostStateDigest);
            frameWriter.WriteDigest(resp.RollingTranscriptDigest);
            writer.WriteLengthPrefixedBytes(frameWriter.WrittenSpan);
        }

        return writer.ToArray();
    }

    public static IReadOnlyList<ResponseEnvelope> DecodeResponseQueue(ReadOnlySpan<byte> data, uint maxArenaNodes = 65_536)
    {
        var reader = new DeterministicBinaryReader(data);
        VerifyHeader(ref reader, WgqoMagic, "WGQO");

        uint count = reader.ReadU32();
        var responses = new ResponseEnvelope[count];
        for (int i = 0; i < (int)count; i++)
        {
            byte[] frameBytes = reader.ReadLengthPrefixedBytes();
            var frameReader = new DeterministicBinaryReader(frameBytes);
            responses[i] = frameReader.ReadResponseEnvelope(maxArenaNodes);
            if (frameReader.Remaining != 0)
            {
                throw new WireFormatException($"Trailing {frameReader.Remaining} bytes in WGQO response frame {i}.");
            }
        }

        if (reader.Remaining != 0)
        {
            throw new WireFormatException($"Trailing {reader.Remaining} bytes after WGQO stream.");
        }

        return responses;
    }

    public static byte[] EncodeSnapshot(SnapshotEnvelope snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        var writer = new DeterministicBinaryWriter(512);
        writer.WriteRawBytes(WgqsMagic);
        writer.WriteU16(SpecVersion);
        writer.WriteSnapshotBodyWithoutOuterDigest(
            snapshot.SessionId,
            snapshot.Sequence,
            snapshot.LogicalTick,
            snapshot.NextEventTick,
            snapshot.ExecutionProfile,
            snapshot.RollingTranscriptDigest,
            snapshot.LogicDigest,
            snapshot.LogicVersion,
            snapshot.StaticDataManifest,
            snapshot.GuestSnapshot);
        writer.WriteDigest(snapshot.SnapshotDigest);
        return writer.ToArray();
    }

    public static SnapshotEnvelope DecodeSnapshot(ReadOnlySpan<byte> data)
    {
        var reader = new DeterministicBinaryReader(data);
        VerifyHeader(ref reader, WgqsMagic, "WGQS");

        string sessionId = reader.ReadString();
        ulong sequence = reader.ReadU64();
        ulong tick = reader.ReadU64();
        ulong? nextEventTick = reader.ReadOptionalU64();
        ExecutionProfile profile = reader.ReadExecutionProfile();
        Sha256Digest transcriptDigest = reader.ReadDigest();
        Sha256Digest logicDigest = reader.ReadDigest();
        SemVer logicVersion = reader.ReadSemVer();

        uint manifestCount = reader.ReadU32();
        var manifest = new StaticDataBindingEntry[manifestCount];
        for (int i = 0; i < (int)manifestCount; i++)
        {
            string ns = reader.ReadString();
            SemVer ver = reader.ReadSemVer();
            var mode = (DataLoadMode)reader.ReadByte();
            Sha256Digest contentDigest = reader.ReadDigest();
            manifest[i] = new StaticDataBindingEntry(ns, ver, mode, contentDigest);
        }

        GuestStateSnapshot guestSnapshot = reader.ReadGuestStateSnapshot(profile.MaxValueArenaNodes);
        Sha256Digest snapshotDigest = reader.ReadDigest();

        if (reader.Remaining != 0)
        {
            throw new WireFormatException($"Trailing {reader.Remaining} bytes after WGQS snapshot.");
        }

        Sha256Digest expectedDigest = CanonicalHasher.ComputeSnapshotDigest(
            sessionId,
            sequence,
            tick,
            nextEventTick,
            profile,
            transcriptDigest,
            logicDigest,
            logicVersion,
            manifest,
            guestSnapshot);

        if (snapshotDigest != expectedDigest)
        {
            throw new WireFormatException(
                $"Snapshot integrity check failed: expected {expectedDigest}, found {snapshotDigest}.");
        }

        return new SnapshotEnvelope(
            sessionId,
            sequence,
            tick,
            nextEventTick,
            profile,
            transcriptDigest,
            logicDigest,
            logicVersion,
            manifest,
            guestSnapshot,
            snapshotDigest);
    }

    public static byte[] EncodeStructuredValuePayload(StructuredValue value)
    {
        var writer = new DeterministicBinaryWriter();
        writer.WriteStructuredValue(value);
        return writer.ToArray();
    }

    public static StructuredValue DecodeStructuredValuePayload(ReadOnlySpan<byte> bytes, uint maxArenaNodes = 65_536)
    {
        var reader = new DeterministicBinaryReader(bytes);
        StructuredValue value = reader.ReadStructuredValue(maxArenaNodes);
        if (reader.Remaining != 0)
        {
            throw new WireFormatException($"Trailing {reader.Remaining} bytes after StructuredValue payload.");
        }
        return value;
    }

    private static void VerifyHeader(ref DeterministicBinaryReader reader, ReadOnlySpan<byte> expectedMagic, string name)
    {
        ReadOnlySpan<byte> magic = reader.ReadRawBytes(4);
        if (!magic.SequenceEqual(expectedMagic))
        {
            throw new WireFormatException($"Invalid {name} magic header.");
        }

        ushort version = reader.ReadU16();
        if (version != SpecVersion)
        {
            throw new WireFormatException($"Unsupported {name} spec version {version} (expected {SpecVersion}).");
        }
    }
}
