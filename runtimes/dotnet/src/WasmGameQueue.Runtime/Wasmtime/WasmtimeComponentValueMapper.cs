using WasmGameQueue.Protocol;
using Wasmtime.Components;

namespace WasmGameQueue.Runtime.Wasmtime;

/// <summary>
/// Maps strongly-typed <c>WasmGameQueue.Protocol</c> types to and from Wasmtime's
/// <see cref="ComponentValue"/> representation matching <c>wit/game-queue.wit</c> field-for-field.
/// </summary>
public static class WasmtimeComponentValueMapper
{
    public static ComponentValue ToComponentValue(Sha256Digest digest) =>
        ComponentValue.Record([
            new("w0", ComponentValue.U64(digest.W0)),
            new("w1", ComponentValue.U64(digest.W1)),
            new("w2", ComponentValue.U64(digest.W2)),
            new("w3", ComponentValue.U64(digest.W3)),
        ]);

    public static Sha256Digest ToSha256Digest(ComponentValue value) =>
        new(
            value.Field("w0").AsU64(),
            value.Field("w1").AsU64(),
            value.Field("w2").AsU64(),
            value.Field("w3").AsU64());

    public static ComponentValue ToComponentValue(SemVer version) =>
        ComponentValue.Record([
            new("major", ComponentValue.U32(version.Major)),
            new("minor", ComponentValue.U32(version.Minor)),
            new("patch", ComponentValue.U32(version.Patch)),
        ]);

    public static SemVer ToSemVer(ComponentValue value) =>
        new(
            value.Field("major").AsU32(),
            value.Field("minor").AsU32(),
            value.Field("patch").AsU32());

    public static ComponentValue ToComponentValue(LogicalClock clock) =>
        ComponentValue.Record([
            new("tick", ComponentValue.U64(clock.Tick)),
            new("sequence", ComponentValue.U64(clock.Sequence)),
        ]);

    public static ComponentValue ToComponentValue(EventSchedule schedule) =>
        schedule.IsScheduled
            ? ComponentValue.Variant("after-ticks", ComponentValue.U64(schedule.DeltaTicks))
            : ComponentValue.Variant("none-scheduled", null!);

    public static EventSchedule ToEventSchedule(ComponentValue value) =>
        value.AsVariant() switch
        {
            "none-scheduled" => EventSchedule.NoneScheduled,
            "after-ticks" => EventSchedule.AfterTicks(value.Payload!.AsU64()),
            string other => throw new InvalidOperationException($"Unknown event-schedule variant '{other}'."),
        };

    public static ComponentValue ToComponentValue(DataLoadMode mode) =>
        mode switch
        {
            DataLoadMode.ReplaceAll => ComponentValue.Enum("replace-all"),
            DataLoadMode.Overlay => ComponentValue.Enum("overlay"),
            _ => throw new ArgumentOutOfRangeException(nameof(mode), mode, null),
        };

    public static ComponentValue ToComponentValue(StructuredValue value)
    {
        var nodes = new ComponentValue[value.Nodes.Count];
        for (int i = 0; i < value.Nodes.Count; i++)
        {
            nodes[i] = ToComponentValue(value.Nodes[i]);
        }

        return ComponentValue.Record([
            new("nodes", ComponentValue.List(nodes)),
        ]);
    }

    public static StructuredValue ToStructuredValue(ComponentValue value, uint maxArenaNodes)
    {
        IReadOnlyList<ComponentValue> rawNodes = value.Field("nodes").AsList();
        var nodes = new ValueNode[rawNodes.Count];
        for (int i = 0; i < rawNodes.Count; i++)
        {
            nodes[i] = ToValueNode(rawNodes[i]);
        }

        return new StructuredValue(nodes, maxArenaNodes, validate: true);
    }

    private static ComponentValue ToComponentValue(ValueNode node)
    {
        switch (node.Kind)
        {
            case ValueNodeKind.Scalar:
                return ComponentValue.Variant("scalar", ToComponentValue(node.AsScalar()));

            case ValueNodeKind.Sequence:
            {
                ReadOnlySpan<uint> seq = node.AsSequence();
                var items = new ComponentValue[seq.Length];
                for (int i = 0; i < seq.Length; i++)
                {
                    items[i] = ComponentValue.U32(seq[i]);
                }
                return ComponentValue.Variant("sequence", ComponentValue.List(items));
            }

            case ValueNodeKind.Mapping:
            {
                ReadOnlySpan<FieldEntry> entries = node.AsMapping();
                var items = new ComponentValue[entries.Length];
                for (int i = 0; i < entries.Length; i++)
                {
                    items[i] = ComponentValue.Record([
                        new("key", ComponentValue.String(entries[i].Key)),
                        new("node-index", ComponentValue.U32(entries[i].NodeIndex)),
                    ]);
                }
                return ComponentValue.Variant("mapping", ComponentValue.List(items));
            }

            case ValueNodeKind.Tagged:
            {
                TaggedEntry tagged = node.AsTagged();
                ComponentValue payloadOpt = tagged.PayloadIndex is uint idx
                    ? ComponentValue.Some(ComponentValue.U32(idx))
                    : ComponentValue.None();

                return ComponentValue.Variant("tagged", ComponentValue.Record([
                    new("tag", ComponentValue.String(tagged.Tag)),
                    new("payload-index", payloadOpt),
                ]));
            }

            default:
                throw new InvalidOperationException($"Unsupported ValueNodeKind {node.Kind}.");
        }
    }

    private static ValueNode ToValueNode(ComponentValue value)
    {
        string caseName = value.AsVariant();
        ComponentValue payload = value.Payload!;

        switch (caseName)
        {
            case "scalar":
                return ValueNode.Scalar(ToScalarValue(payload));

            case "sequence":
            {
                IReadOnlyList<ComponentValue> list = payload.AsList();
                var indices = new uint[list.Count];
                for (int i = 0; i < list.Count; i++)
                {
                    indices[i] = list[i].AsU32();
                }
                return ValueNode.Sequence(indices);
            }

            case "mapping":
            {
                IReadOnlyList<ComponentValue> list = payload.AsList();
                var entries = new FieldEntry[list.Count];
                for (int i = 0; i < list.Count; i++)
                {
                    entries[i] = new FieldEntry(
                        list[i].Field("key").AsString(),
                        list[i].Field("node-index").AsU32());
                }
                return ValueNode.Mapping(entries);
            }

            case "tagged":
            {
                string tag = payload.Field("tag").AsString();
                ComponentValue optIdx = payload.Field("payload-index");
                uint? idx = optIdx.IsSome ? optIdx.Payload!.AsU32() : null;
                return ValueNode.Tagged(tag, idx);
            }

            default:
                throw new InvalidOperationException($"Unknown value-node variant '{caseName}'.");
        }
    }

    private static ComponentValue ToComponentValue(ScalarValue scalar)
    {
        switch (scalar.Kind)
        {
            case ScalarKind.NoneVal:
                return ComponentValue.Variant("none-val", null!);
            case ScalarKind.BoolVal:
                return ComponentValue.Variant("bool-val", ComponentValue.Bool(scalar.AsBool()));
            case ScalarKind.S32Val:
                return ComponentValue.Variant("s32-val", ComponentValue.S32(scalar.AsS32()));
            case ScalarKind.S64Val:
                return ComponentValue.Variant("s64-val", ComponentValue.S64(scalar.AsS64()));
            case ScalarKind.U32Val:
                return ComponentValue.Variant("u32-val", ComponentValue.U32(scalar.AsU32()));
            case ScalarKind.U64Val:
                return ComponentValue.Variant("u64-val", ComponentValue.U64(scalar.AsU64()));
            case ScalarKind.F32Val:
                return ComponentValue.Variant("f32-val", ComponentValue.F32(scalar.AsF32()));
            case ScalarKind.F64Val:
                return ComponentValue.Variant("f64-val", ComponentValue.F64(scalar.AsF64()));
            case ScalarKind.StrVal:
                return ComponentValue.Variant("str-val", ComponentValue.String(scalar.AsStr()));
            case ScalarKind.BytesVal:
                return ComponentValue.Variant("bytes-val", ToByteList(scalar.AsBytes()));
            default:
                throw new InvalidOperationException($"Unsupported ScalarKind {scalar.Kind}.");
        }
    }

    private static ScalarValue ToScalarValue(ComponentValue value)
    {
        string caseName = value.AsVariant();
        return caseName switch
        {
            "none-val" => ScalarValue.None(),
            "bool-val" => ScalarValue.Bool(value.Payload!.AsBool()),
            "s32-val" => ScalarValue.S32(value.Payload!.AsS32()),
            "s64-val" => ScalarValue.S64(value.Payload!.AsS64()),
            "u32-val" => ScalarValue.U32(value.Payload!.AsU32()),
            "u64-val" => ScalarValue.U64(value.Payload!.AsU64()),
            "f32-val" => ScalarValue.F32(value.Payload!.AsF32()),
            "f64-val" => ScalarValue.F64(value.Payload!.AsF64()),
            "str-val" => ScalarValue.Str(value.Payload!.AsString()),
            "bytes-val" => ScalarValue.Bytes(FromByteList(value.Payload!)),
            _ => throw new InvalidOperationException($"Unknown scalar-value variant '{caseName}'."),
        };
    }

    private static ComponentValue ToByteList(ReadOnlySpan<byte> bytes)
    {
        var list = new ComponentValue[bytes.Length];
        for (int i = 0; i < bytes.Length; i++)
        {
            list[i] = ComponentValue.U8(bytes[i]);
        }
        return ComponentValue.List(list);
    }

    private static byte[] FromByteList(ComponentValue listValue)
    {
        IReadOnlyList<ComponentValue> list = listValue.AsList();
        var bytes = new byte[list.Count];
        for (int i = 0; i < list.Count; i++)
        {
            bytes[i] = list[i].AsU8();
        }
        return bytes;
    }

    public static ComponentValue ToComponentValue(SessionInit init) =>
        ComponentValue.Record([
            new("session-id", ComponentValue.String(init.SessionId)),
            new("initial-seed", ComponentValue.U64(init.InitialSeed)),
            new("clock", ToComponentValue(init.Clock)),
            new("params", ToComponentValue(init.Params)),
        ]);

    public static ComponentValue ToComponentValue(StaticDataPack pack) =>
        ComponentValue.Record([
            new("namespace", ComponentValue.String(pack.Namespace)),
            new("schema-version", ToComponentValue(pack.SchemaVersion)),
            new("content-digest", ToComponentValue(pack.ContentDigest)),
            new("mode", ToComponentValue(pack.Mode)),
            new("payload", ToComponentValue(pack.Payload)),
        ]);

    public static ComponentValue ToComponentValue(DomainCommand command) =>
        ComponentValue.Record([
            new("clock", ToComponentValue(command.Clock)),
            new("actor-id", command.ActorId is not null
                ? ComponentValue.Some(ComponentValue.String(command.ActorId))
                : ComponentValue.None()),
            new("command-kind", ComponentValue.String(command.CommandKind)),
            new("payload", ToComponentValue(command.Payload)),
        ]);

    public static DomainEvent ToDomainEvent(ComponentValue value, uint maxArenaNodes) =>
        new(
            value.Field("event-kind").AsString(),
            ToStructuredValue(value.Field("payload"), maxArenaNodes));

    public static CommandOutcome ToCommandOutcome(ComponentValue value, uint maxArenaNodes)
    {
        StructuredValue response = ToStructuredValue(value.Field("response"), maxArenaNodes);
        IReadOnlyList<ComponentValue> rawEvents = value.Field("events").AsList();
        var events = new DomainEvent[rawEvents.Count];
        for (int i = 0; i < rawEvents.Count; i++)
        {
            events[i] = ToDomainEvent(rawEvents[i], maxArenaNodes);
        }
        EventSchedule schedule = ToEventSchedule(value.Field("schedule"));
        return new CommandOutcome(response, events, schedule);
    }

    public static TickOutcome ToTickOutcome(ComponentValue value, uint maxArenaNodes)
    {
        IReadOnlyList<ComponentValue> rawEvents = value.Field("events").AsList();
        var events = new DomainEvent[rawEvents.Count];
        for (int i = 0; i < rawEvents.Count; i++)
        {
            events[i] = ToDomainEvent(rawEvents[i], maxArenaNodes);
        }
        EventSchedule schedule = ToEventSchedule(value.Field("schedule"));
        return new TickOutcome(events, schedule);
    }

    public static DomainRejection ToDomainRejection(ComponentValue value, uint maxArenaNodes) =>
        new(
            value.Field("code").AsString(),
            value.Field("message").AsString(),
            ToStructuredValue(value.Field("details"), maxArenaNodes));

    public static LifecycleFailure ToLifecycleFailure(ComponentValue value) =>
        new(
            value.Field("code").AsString(),
            value.Field("message").AsString());

    public static ComponentValue ToComponentValue(GuestStateSnapshot snapshot) =>
        ComponentValue.Record([
            new("schema-version", ToComponentValue(snapshot.SchemaVersion)),
            new("tick", ComponentValue.U64(snapshot.Tick)),
            new("schedule", ToComponentValue(snapshot.Schedule)),
            new("state-digest", ToComponentValue(snapshot.StateDigest)),
            new("structured-state", ToComponentValue(snapshot.StructuredState)),
            new("auxiliary-blob", ToByteList(snapshot.AuxiliaryBlob.Span)),
        ]);

    public static GuestStateSnapshot ToGuestStateSnapshot(ComponentValue value, uint maxArenaNodes) =>
        new(
            ToSemVer(value.Field("schema-version")),
            value.Field("tick").AsU64(),
            ToEventSchedule(value.Field("schedule")),
            ToSha256Digest(value.Field("state-digest")),
            ToStructuredValue(value.Field("structured-state"), maxArenaNodes),
            FromByteList(value.Field("auxiliary-blob")));

    public static ComponentDescriptor ToComponentDescriptor(ComponentValue value) =>
        new(
            value.Field("game-id").AsString(),
            ToSemVer(value.Field("logic-version")),
            ToSemVer(value.Field("state-schema-version")));
}
