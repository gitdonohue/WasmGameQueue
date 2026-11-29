using System.Buffers;
using System.Buffers.Binary;
using System.Text;

namespace WasmGameQueue.Protocol;

/// <summary>
/// Deterministic little-endian binary writer used by both canonical hashing and wire codecs.
/// </summary>
public sealed class DeterministicBinaryWriter
{
    private readonly ArrayBufferWriter<byte> _buffer;

    public DeterministicBinaryWriter(int initialCapacity = 256)
    {
        _buffer = new ArrayBufferWriter<byte>(initialCapacity);
    }

    public ReadOnlySpan<byte> WrittenSpan => _buffer.WrittenSpan;
    public byte[] ToArray() => _buffer.WrittenSpan.ToArray();

    public void WriteRawBytes(ReadOnlySpan<byte> bytes)
    {
        Span<byte> dest = _buffer.GetSpan(bytes.Length);
        bytes.CopyTo(dest);
        _buffer.Advance(bytes.Length);
    }

    public void WriteByte(byte value)
    {
        Span<byte> dest = _buffer.GetSpan(1);
        dest[0] = value;
        _buffer.Advance(1);
    }

    public void WriteBool(bool value) => WriteByte(value ? (byte)1 : (byte)0);

    public void WriteU16(ushort value)
    {
        Span<byte> dest = _buffer.GetSpan(2);
        BinaryPrimitives.WriteUInt16LittleEndian(dest, value);
        _buffer.Advance(2);
    }

    public void WriteS32(int value)
    {
        Span<byte> dest = _buffer.GetSpan(4);
        BinaryPrimitives.WriteInt32LittleEndian(dest, value);
        _buffer.Advance(4);
    }

    public void WriteU32(uint value)
    {
        Span<byte> dest = _buffer.GetSpan(4);
        BinaryPrimitives.WriteUInt32LittleEndian(dest, value);
        _buffer.Advance(4);
    }

    public void WriteS64(long value)
    {
        Span<byte> dest = _buffer.GetSpan(8);
        BinaryPrimitives.WriteInt64LittleEndian(dest, value);
        _buffer.Advance(8);
    }

    public void WriteU64(ulong value)
    {
        Span<byte> dest = _buffer.GetSpan(8);
        BinaryPrimitives.WriteUInt64LittleEndian(dest, value);
        _buffer.Advance(8);
    }

    public void WriteCanonicalF32(float value) => WriteU32(ScalarValue.CanonicalizeF32Bits(value));
    public void WriteCanonicalF64(double value) => WriteU64(ScalarValue.CanonicalizeF64Bits(value));

    public void WriteLengthPrefixedBytes(ReadOnlySpan<byte> bytes)
    {
        WriteU32((uint)bytes.Length);
        WriteRawBytes(bytes);
    }

    public void WriteString(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        int byteCount = Encoding.UTF8.GetByteCount(value);
        WriteU32((uint)byteCount);
        Span<byte> dest = _buffer.GetSpan(byteCount);
        Encoding.UTF8.GetBytes(value, dest);
        _buffer.Advance(byteCount);
    }

    public void WriteOptionalString(string? value)
    {
        if (value is null)
        {
            WriteBool(false);
        }
        else
        {
            WriteBool(true);
            WriteString(value);
        }
    }

    public void WriteOptionalU64(ulong? value)
    {
        if (value is ulong v)
        {
            WriteBool(true);
            WriteU64(v);
        }
        else
        {
            WriteBool(false);
        }
    }

    public void WriteDigest(Sha256Digest digest)
    {
        Span<byte> dest = _buffer.GetSpan(Sha256Digest.ByteLength);
        digest.WriteBytes(dest);
        _buffer.Advance(Sha256Digest.ByteLength);
    }

    public void WriteOptionalDigest(Sha256Digest? digest)
    {
        if (digest is Sha256Digest d)
        {
            WriteBool(true);
            WriteDigest(d);
        }
        else
        {
            WriteBool(false);
        }
    }

    public void WriteSemVer(SemVer version)
    {
        WriteU32(version.Major);
        WriteU32(version.Minor);
        WriteU32(version.Patch);
    }

    public void WriteEventSchedule(EventSchedule schedule)
    {
        WriteBool(schedule.IsScheduled);
        if (schedule.IsScheduled)
        {
            WriteU64(schedule.DeltaTicks);
        }
    }

    public void WriteExecutionProfile(ExecutionProfile profile)
    {
        WriteU32(profile.MaxLinearMemoryPages);
        WriteU32(profile.MaxTableElements);
        WriteU32(profile.MaxValueArenaNodes);
        WriteS32(profile.MaxWasmStackBytes);
        WriteU32(profile.MaxZeroTickCascades);
        WriteU32(profile.MaxEventsPerAdvance);
        WriteOptionalU64(profile.FuelPerCall);
        WriteBool(profile.EnableSimd);
    }

    public void WriteStructuredValue(StructuredValue value)
    {
        WriteU32((uint)value.Nodes.Count);
        for (int i = 0; i < value.Nodes.Count; i++)
        {
            ValueNode node = value.Nodes[i];
            WriteByte((byte)node.Kind);
            switch (node.Kind)
            {
                case ValueNodeKind.Scalar:
                    ScalarValue scalar = node.AsScalar();
                    WriteByte((byte)scalar.Kind);
                    switch (scalar.Kind)
                    {
                        case ScalarKind.NoneVal:
                            break;
                        case ScalarKind.BoolVal:
                            WriteBool(scalar.AsBool());
                            break;
                        case ScalarKind.S32Val:
                            WriteS32(scalar.AsS32());
                            break;
                        case ScalarKind.S64Val:
                            WriteS64(scalar.AsS64());
                            break;
                        case ScalarKind.U32Val:
                            WriteU32(scalar.AsU32());
                            break;
                        case ScalarKind.U64Val:
                            WriteU64(scalar.AsU64());
                            break;
                        case ScalarKind.F32Val:
                            WriteU32(scalar.AsCanonicalF32Bits());
                            break;
                        case ScalarKind.F64Val:
                            WriteU64(scalar.AsCanonicalF64Bits());
                            break;
                        case ScalarKind.StrVal:
                            WriteString(scalar.AsStr());
                            break;
                        case ScalarKind.BytesVal:
                            WriteLengthPrefixedBytes(scalar.AsBytes());
                            break;
                    }
                    break;

                case ValueNodeKind.Sequence:
                    ReadOnlySpan<uint> seq = node.AsSequence();
                    WriteU32((uint)seq.Length);
                    foreach (uint idx in seq)
                    {
                        WriteU32(idx);
                    }
                    break;

                case ValueNodeKind.Mapping:
                    ReadOnlySpan<FieldEntry> map = node.AsMapping();
                    WriteU32((uint)map.Length);
                    foreach (FieldEntry entry in map)
                    {
                        WriteString(entry.Key);
                        WriteU32(entry.NodeIndex);
                    }
                    break;

                case ValueNodeKind.Tagged:
                    TaggedEntry tagged = node.AsTagged();
                    WriteString(tagged.Tag);
                    if (tagged.PayloadIndex is uint payloadIdx)
                    {
                        WriteBool(true);
                        WriteU32(payloadIdx);
                    }
                    else
                    {
                        WriteBool(false);
                    }
                    break;
            }
        }
    }

    public void WriteDomainEvent(DomainEvent ev)
    {
        WriteString(ev.EventKind);
        WriteStructuredValue(ev.Payload);
    }

    public void WriteComponentDescriptor(ComponentDescriptor desc)
    {
        WriteString(desc.GameId);
        WriteSemVer(desc.LogicVersion);
        WriteSemVer(desc.StateSchemaVersion);
    }

    public void WriteGuestStateSnapshot(GuestStateSnapshot snapshot)
    {
        WriteSemVer(snapshot.SchemaVersion);
        WriteU64(snapshot.Tick);
        WriteEventSchedule(snapshot.Schedule);
        WriteDigest(snapshot.StateDigest);
        WriteStructuredValue(snapshot.StructuredState);
        WriteLengthPrefixedBytes(snapshot.AuxiliaryBlob.Span);
    }

    public void WriteCommandEnvelope(CommandEnvelope envelope)
    {
        WriteU64(envelope.Sequence);
        WriteU64(envelope.LogicalTick);
        WriteByte((byte)envelope.Command.Kind);

        switch (envelope.Command)
        {
            case InitSessionCommand init:
                WriteString(init.SessionId);
                WriteU64(init.InitialSeed);
                WriteExecutionProfile(init.Profile);
                WriteStructuredValue(init.Params);
                break;

            case LoadLogicCommand loadLogic:
                WriteDigest(loadLogic.LogicDigest);
                break;

            case LoadStaticDataCommand loadData:
                WriteString(loadData.Namespace);
                WriteSemVer(loadData.SchemaVersion);
                WriteDigest(loadData.ContentDigest);
                WriteByte((byte)loadData.Mode);
                break;

            case RemoveStaticDataCommand removeData:
                WriteString(removeData.Namespace);
                break;

            case DomainQueueCommand domain:
                WriteOptionalString(domain.ActorId);
                WriteString(domain.CommandKind);
                WriteStructuredValue(domain.Payload);
                break;

            case AdvanceClockCommand:
                break;

            case UpgradeLogicCommand upgrade:
                WriteDigest(upgrade.TargetLogicDigest);
                WriteStructuredValue(upgrade.MigrationParams);
                break;

            case CreateSnapshotCommand:
                break;

            case RestoreSnapshotCommand restore:
                WriteDigest(restore.SnapshotDigest);
                break;

            case AssertStateHashCommand assertHash:
                WriteDigest(assertHash.ExpectedStateDigest);
                break;

            default:
                throw new InvalidOperationException($"Unsupported command type: {envelope.Command.GetType().Name}");
        }
    }

    public void WriteResponseBodyWithoutTranscript(
        ulong sequence,
        ulong logicalTick,
        IReadOnlyList<ScheduledEventStep> scheduledSteps,
        OutcomeStatus status,
        ResponsePayload payload,
        ulong? nextEventTick,
        Sha256Digest? postStateDigest)
    {
        WriteU64(sequence);
        WriteU64(logicalTick);
        WriteU32((uint)scheduledSteps.Count);
        foreach (ScheduledEventStep step in scheduledSteps)
        {
            WriteU64(step.Tick);
            WriteU32((uint)step.Events.Count);
            foreach (DomainEvent ev in step.Events)
            {
                WriteDomainEvent(ev);
            }
        }

        WriteByte((byte)status);
        WriteByte((byte)payload.PayloadKind);
        switch (payload)
        {
            case ControlAckPayload ack:
                WriteByte((byte)ack.AcknowledgedCommand);
                if (ack.Component is ComponentDescriptor desc)
                {
                    WriteBool(true);
                    WriteComponentDescriptor(desc);
                }
                else
                {
                    WriteBool(false);
                }
                WriteOptionalDigest(ack.SnapshotDigest);
                break;

            case DomainAppliedPayload applied:
                WriteStructuredValue(applied.Response);
                WriteU32((uint)applied.Events.Count);
                foreach (DomainEvent ev in applied.Events)
                {
                    WriteDomainEvent(ev);
                }
                break;

            case DomainRejectedPayload rejected:
                WriteString(rejected.Rejection.Code);
                WriteString(rejected.Rejection.Message);
                WriteStructuredValue(rejected.Rejection.Details);
                break;

            case LifecycleFaultPayload lifecycleFault:
                WriteString(lifecycleFault.Failure.Code);
                WriteString(lifecycleFault.Failure.Message);
                WriteU64(lifecycleFault.FaultTick);
                break;

            case TrapFaultPayload trapFault:
                WriteByte((byte)trapFault.TrapCode);
                WriteU64(trapFault.FaultTick);
                break;

            default:
                throw new InvalidOperationException($"Unsupported response payload: {payload.GetType().Name}");
        }

        WriteOptionalU64(nextEventTick);
        WriteOptionalDigest(postStateDigest);
    }

    public void WriteSnapshotBodyWithoutOuterDigest(
        string sessionId,
        ulong sequence,
        ulong logicalTick,
        ulong? nextEventTick,
        ExecutionProfile executionProfile,
        Sha256Digest rollingTranscriptDigest,
        Sha256Digest logicDigest,
        SemVer logicVersion,
        IReadOnlyList<StaticDataBindingEntry> staticDataManifest,
        GuestStateSnapshot guestSnapshot)
    {
        WriteString(sessionId);
        WriteU64(sequence);
        WriteU64(logicalTick);
        WriteOptionalU64(nextEventTick);
        WriteExecutionProfile(executionProfile);
        WriteDigest(rollingTranscriptDigest);
        WriteDigest(logicDigest);
        WriteSemVer(logicVersion);
        WriteU32((uint)staticDataManifest.Count);
        foreach (StaticDataBindingEntry entry in staticDataManifest)
        {
            WriteString(entry.Namespace);
            WriteSemVer(entry.SchemaVersion);
            WriteByte((byte)entry.Mode);
            WriteDigest(entry.ContentDigest);
        }
        WriteGuestStateSnapshot(guestSnapshot);
    }
}

/// <summary>
/// Domain-separated SHA-256 canonical hashing per <c>docs/architecture.md</c> §6.4.
/// </summary>
public static class CanonicalHasher
{
    private static ReadOnlySpan<byte> CommandDomainPrefix => "WGQ-CMD\x01"u8;
    private static ReadOnlySpan<byte> ResponseDomainPrefix => "WGQ-RSP\x01"u8;
    private static ReadOnlySpan<byte> ValueDomainPrefix => "WGQ-VAL\x01"u8;
    private static ReadOnlySpan<byte> SnapshotDomainPrefix => "WGQ-SNP\x01"u8;
    private static ReadOnlySpan<byte> TranscriptDomainPrefix => "WGQ-TRN\x01"u8;

    public static Sha256Digest HashWasmBytes(ReadOnlySpan<byte> wasmBytes) =>
        Sha256Digest.Compute(wasmBytes);

    public static Sha256Digest HashStructuredValue(StructuredValue value)
    {
        var writer = new DeterministicBinaryWriter();
        writer.WriteRawBytes(ValueDomainPrefix);
        writer.WriteStructuredValue(value);
        return Sha256Digest.Compute(writer.WrittenSpan);
    }

    public static Sha256Digest HashCommand(CommandEnvelope command)
    {
        var writer = new DeterministicBinaryWriter();
        writer.WriteRawBytes(CommandDomainPrefix);
        writer.WriteCommandEnvelope(command);
        return Sha256Digest.Compute(writer.WrittenSpan);
    }

    public static Sha256Digest HashResponseBody(
        ulong sequence,
        ulong logicalTick,
        IReadOnlyList<ScheduledEventStep> scheduledSteps,
        OutcomeStatus status,
        ResponsePayload payload,
        ulong? nextEventTick,
        Sha256Digest? postStateDigest)
    {
        var writer = new DeterministicBinaryWriter();
        writer.WriteRawBytes(ResponseDomainPrefix);
        writer.WriteResponseBodyWithoutTranscript(
            sequence,
            logicalTick,
            scheduledSteps,
            status,
            payload,
            nextEventTick,
            postStateDigest);
        return Sha256Digest.Compute(writer.WrittenSpan);
    }

    public static Sha256Digest AdvanceTranscriptDigest(
        Sha256Digest previousTranscriptDigest,
        Sha256Digest commandDigest,
        Sha256Digest responseBodyDigest)
    {
        var writer = new DeterministicBinaryWriter(112);
        writer.WriteRawBytes(TranscriptDomainPrefix);
        writer.WriteDigest(previousTranscriptDigest);
        writer.WriteDigest(commandDigest);
        writer.WriteDigest(responseBodyDigest);
        return Sha256Digest.Compute(writer.WrittenSpan);
    }

    public static Sha256Digest ComputeSnapshotDigest(
        string sessionId,
        ulong sequence,
        ulong logicalTick,
        ulong? nextEventTick,
        ExecutionProfile executionProfile,
        Sha256Digest rollingTranscriptDigest,
        Sha256Digest logicDigest,
        SemVer logicVersion,
        IReadOnlyList<StaticDataBindingEntry> staticDataManifest,
        GuestStateSnapshot guestSnapshot)
    {
        var writer = new DeterministicBinaryWriter(512);
        writer.WriteRawBytes(SnapshotDomainPrefix);
        writer.WriteSnapshotBodyWithoutOuterDigest(
            sessionId,
            sequence,
            logicalTick,
            nextEventTick,
            executionProfile,
            rollingTranscriptDigest,
            logicDigest,
            logicVersion,
            staticDataManifest,
            guestSnapshot);
        return Sha256Digest.Compute(writer.WrittenSpan);
    }
}
