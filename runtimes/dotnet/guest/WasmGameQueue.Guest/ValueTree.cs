using System.Text;
using Types = GameComponentWorld.wit.Imports.wasmGameQueue.core.v0_1_0.ITypesImports;

namespace WasmGameQueue.Guest;

/// <summary>Canonical pre-order StructuredValue tree builder (sorts map keys by UTF-8 bytes).</summary>
internal abstract class VTree
{
    public static VTree Bool(bool v) => new Scalar(Types.ScalarValue.BoolVal(v));
    public static VTree S32(int v) => new Scalar(Types.ScalarValue.S32Val(v));
    public static VTree S64(long v) => new Scalar(Types.ScalarValue.S64Val(v));
    public static VTree U32(uint v) => new Scalar(Types.ScalarValue.U32Val(v));
    public static VTree U64(ulong v) => new Scalar(Types.ScalarValue.U64Val(v));
    public static VTree F64(double v) => new Scalar(Types.ScalarValue.F64Val(Numeric.CanonicalizeF64(v)));
    public static VTree Str(string v) => new Scalar(Types.ScalarValue.StrVal(v));
    public static VTree Seq(IEnumerable<VTree> items) => new Sequence(items.ToList());

    public static VTree Map(params (string Key, VTree Value)[] entries)
    {
        var sorted = entries.ToList();
        sorted.Sort((a, b) => ByteCompare(a.Key, b.Key));
        return new Mapping(sorted);
    }

    public Types.StructuredValue ToStructuredValue()
    {
        var nodes = new List<Types.ValueNode>();
        Emit(nodes);
        return new Types.StructuredValue(nodes);
    }

    public static Types.StructuredValue Empty() => new(new List<Types.ValueNode>());

    internal static int ByteCompare(string a, string b) =>
        Encoding.UTF8.GetBytes(a).AsSpan().SequenceCompareTo(Encoding.UTF8.GetBytes(b));

    protected abstract uint Emit(List<Types.ValueNode> nodes);

    private sealed class Scalar(Types.ScalarValue value) : VTree
    {
        protected override uint Emit(List<Types.ValueNode> nodes)
        {
            uint idx = (uint)nodes.Count;
            nodes.Add(Types.ValueNode.Scalar(value));
            return idx;
        }
    }

    private sealed class Sequence(List<VTree> items) : VTree
    {
        protected override uint Emit(List<Types.ValueNode> nodes)
        {
            uint idx = (uint)nodes.Count;
            nodes.Add(Types.ValueNode.Scalar(Types.ScalarValue.NoneVal()));
            var children = new uint[items.Count];
            for (int i = 0; i < items.Count; i++) children[i] = items[i].Emit(nodes);
            nodes[(int)idx] = Types.ValueNode.Sequence(children);
            return idx;
        }
    }

    private sealed class Mapping(List<(string Key, VTree Value)> entries) : VTree
    {
        protected override uint Emit(List<Types.ValueNode> nodes)
        {
            uint idx = (uint)nodes.Count;
            nodes.Add(Types.ValueNode.Scalar(Types.ScalarValue.NoneVal()));
            var fields = new List<Types.FieldEntry>(entries.Count);
            foreach ((string key, VTree value) in entries)
            {
                fields.Add(new Types.FieldEntry(key, value.Emit(nodes)));
            }

            nodes[(int)idx] = Types.ValueNode.Mapping(fields);
            return idx;
        }
    }
}

/// <summary>Typed readers over a flat StructuredValue arena.</summary>
internal readonly struct ArenaView(Types.StructuredValue value)
{
    public bool IsEmpty => value.nodes.Count == 0;

    private Types.ValueNode? Node(uint idx) => idx < value.nodes.Count ? value.nodes[(int)idx] : null;

    public uint? GetField(uint mapIdx, string key)
    {
        Types.ValueNode? node = Node(mapIdx);
        if (node is null || node.Tag != Types.ValueNode.Tags.Mapping) return null;
        foreach (Types.FieldEntry entry in node.AsMapping)
        {
            if (entry.key == key) return entry.nodeIndex;
        }

        return null;
    }

    private Types.ScalarValue? Scalar(uint idx)
    {
        Types.ValueNode? node = Node(idx);
        return node is { Tag: Types.ValueNode.Tags.Scalar } ? node.AsScalar : null;
    }

    public string? Str(uint idx) =>
        Scalar(idx) is { Tag: Types.ScalarValue.Tags.StrVal } s ? s.AsStrVal : null;

    public uint? U32(uint idx) => Scalar(idx) switch
    {
        { Tag: Types.ScalarValue.Tags.U32Val } s => s.AsU32Val,
        { Tag: Types.ScalarValue.Tags.S32Val } s when s.AsS32Val >= 0 => (uint)s.AsS32Val,
        { Tag: Types.ScalarValue.Tags.U64Val } s when s.AsU64Val <= uint.MaxValue => (uint)s.AsU64Val,
        _ => null,
    };

    public ulong? U64(uint idx) => Scalar(idx) switch
    {
        { Tag: Types.ScalarValue.Tags.U64Val } s => s.AsU64Val,
        { Tag: Types.ScalarValue.Tags.U32Val } s => s.AsU32Val,
        { Tag: Types.ScalarValue.Tags.S64Val } s when s.AsS64Val >= 0 => (ulong)s.AsS64Val,
        _ => null,
    };

    public int? S32(uint idx) => Scalar(idx) switch
    {
        { Tag: Types.ScalarValue.Tags.S32Val } s => s.AsS32Val,
        _ => null,
    };

    public long? S64(uint idx) => Scalar(idx) switch
    {
        { Tag: Types.ScalarValue.Tags.S64Val } s => s.AsS64Val,
        { Tag: Types.ScalarValue.Tags.S32Val } s => s.AsS32Val,
        _ => null,
    };

    public double? F64(uint idx) => Scalar(idx) switch
    {
        { Tag: Types.ScalarValue.Tags.F64Val } s => Numeric.CanonicalizeF64(s.AsF64Val),
        { Tag: Types.ScalarValue.Tags.F32Val } s => Numeric.CanonicalizeF64(s.AsF32Val),
        _ => null,
    };

    public bool? Bool(uint idx) =>
        Scalar(idx) is { Tag: Types.ScalarValue.Tags.BoolVal } s ? s.AsBoolVal : null;

    public uint[]? Seq(uint idx)
    {
        Types.ValueNode? node = Node(idx);
        return node is { Tag: Types.ValueNode.Tags.Sequence } ? node.AsSequence : null;
    }

    public string? FieldStr(uint map, string key) => GetField(map, key) is { } i ? Str(i) : null;
    public uint? FieldU32(uint map, string key) => GetField(map, key) is { } i ? U32(i) : null;
    public ulong? FieldU64(uint map, string key) => GetField(map, key) is { } i ? U64(i) : null;
    public double? FieldF64(uint map, string key) => GetField(map, key) is { } i ? F64(i) : null;
    public bool? FieldBool(uint map, string key) => GetField(map, key) is { } i ? Bool(i) : null;
    public uint[]? FieldSeq(uint map, string key) => GetField(map, key) is { } i ? Seq(i) : null;
}
