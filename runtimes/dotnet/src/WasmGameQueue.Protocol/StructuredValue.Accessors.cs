namespace WasmGameQueue.Protocol;

/// <summary>
/// Typed, non-throwing field accessors over mapping nodes in a <see cref="StructuredValue"/> arena,
/// mirroring <c>get_field</c> / <c>get_u32</c> / ... in the Rust <c>wasm-game-queue-protocol</c> crate.
/// Missing fields or fields of a different scalar kind yield the type's default value.
/// </summary>
public sealed partial class StructuredValue
{
    /// <summary>Returns a reader over the mapping node at <paramref name="mapNodeIdx"/> (the root by default).</summary>
    public StructuredValueReader Reader(uint mapNodeIdx = 0) => new(this, mapNodeIdx);

    public bool TryGetField(uint mapNodeIdx, string key, out uint valueNodeIdx)
    {
        if (mapNodeIdx < (uint)_nodes.Length && _nodes[mapNodeIdx].Kind == ValueNodeKind.Mapping)
        {
            foreach (FieldEntry entry in _nodes[mapNodeIdx].AsMapping())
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

    /// <summary>Resolves <paramref name="key"/> to a scalar of exactly <paramref name="kind"/>.</summary>
    public bool TryGetScalar(uint mapNodeIdx, string key, ScalarKind kind, out ScalarValue scalar)
    {
        if (TryGetField(mapNodeIdx, key, out uint idx) &&
            _nodes[idx].Kind == ValueNodeKind.Scalar &&
            _nodes[idx].AsScalar().Kind == kind)
        {
            scalar = _nodes[idx].AsScalar();
            return true;
        }

        scalar = default;
        return false;
    }

    public string? GetStr(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.StrVal, out ScalarValue s) ? s.AsStr() : null;

    public bool GetBool(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.BoolVal, out ScalarValue s) && s.AsBool();

    public int GetS32(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.S32Val, out ScalarValue s) ? s.AsS32() : 0;

    public long GetS64(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.S64Val, out ScalarValue s) ? s.AsS64() : 0;

    public uint GetU32(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.U32Val, out ScalarValue s) ? s.AsU32() : 0;

    public ulong GetU64(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.U64Val, out ScalarValue s) ? s.AsU64() : 0;

    public double GetF64(uint mapNodeIdx, string key) =>
        TryGetScalar(mapNodeIdx, key, ScalarKind.F64Val, out ScalarValue s) ? s.AsF64() : 0.0;

    /// <summary>Child node indices of the sequence field <paramref name="key"/>, or empty when absent.</summary>
    public ReadOnlySpan<uint> GetSequence(uint mapNodeIdx, string key) =>
        TryGetField(mapNodeIdx, key, out uint idx) && _nodes[idx].Kind == ValueNodeKind.Sequence
            ? _nodes[idx].AsSequence()
            : [];
}

/// <summary>Typed field accessors bound to one mapping node of a <see cref="StructuredValue"/> arena.</summary>
public readonly record struct StructuredValueReader(StructuredValue Value, uint Node)
{
    public bool Has(string key) => Value.TryGetField(Node, key, out _);

    public string? Str(string key) => Value.GetStr(Node, key);
    public string StrOrEmpty(string key) => Value.GetStr(Node, key) ?? string.Empty;
    public bool Bool(string key) => Value.GetBool(Node, key);
    public int S32(string key) => Value.GetS32(Node, key);
    public long S64(string key) => Value.GetS64(Node, key);
    public uint U32(string key) => Value.GetU32(Node, key);
    public ulong U64(string key) => Value.GetU64(Node, key);
    public double F64(string key) => Value.GetF64(Node, key);

    /// <summary>Reader over the mapping stored in field <paramref name="key"/>, if present.</summary>
    public StructuredValueReader? Child(string key) =>
        Value.TryGetField(Node, key, out uint idx) ? new StructuredValueReader(Value, idx) : null;

    /// <summary>Decodes the nested mapping in field <paramref name="key"/>; a missing field decodes as all defaults.</summary>
    public T Nested<T>(string key, Func<StructuredValueReader, T> decode) =>
        decode(Child(key) ?? new StructuredValueReader(Value, uint.MaxValue));

    /// <summary>Decodes the nested mapping in field <paramref name="key"/>, or returns null when it is missing.</summary>
    public T? NestedOrNull<T>(string key, Func<StructuredValueReader, T> decode)
        where T : class =>
        Child(key) is { } child ? decode(child) : null;

    /// <summary>Decodes each element of the sequence field <paramref name="key"/>; a missing field yields an empty list.</summary>
    public IReadOnlyList<T> Sequence<T>(string key, Func<StructuredValueReader, T> decode)
    {
        ReadOnlySpan<uint> children = Value.GetSequence(Node, key);
        var items = new List<T>(children.Length);
        foreach (uint child in children)
        {
            items.Add(decode(new StructuredValueReader(Value, child)));
        }
        return items;
    }
}
