using System.Text;

namespace WasmGameQueue.Protocol;

/// <summary>
/// Discriminant for <see cref="ScalarValue"/>, matching WIT <c>variant scalar-value</c>.
/// </summary>
public enum ScalarKind : byte
{
    NoneVal = 0,
    BoolVal = 1,
    S32Val = 2,
    S64Val = 3,
    U32Val = 4,
    U64Val = 5,
    F32Val = 6,
    F64Val = 7,
    StrVal = 8,
    BytesVal = 9,
}

/// <summary>
/// Primitive scalar value lifted/lowered via the Canonical ABI without wire serialization.
/// Floating-point NaNs are canonicalized to IEEE-754 positive quiet NaN bits.
/// </summary>
public readonly struct ScalarValue : IEquatable<ScalarValue>
{
    public const uint CanonicalQuietNaNF32Bits = 0x7fc0_0000u;
    public const ulong CanonicalQuietNaNF64Bits = 0x7ff8_0000_0000_0000UL;

    private readonly ulong _bits;
    private readonly object? _refPayload;

    public ScalarKind Kind { get; }

    private ScalarValue(ScalarKind kind, ulong bits = 0, object? refPayload = null)
    {
        Kind = kind;
        _bits = bits;
        _refPayload = refPayload;
    }

    public static uint CanonicalizeF32Bits(float value) =>
        float.IsNaN(value) ? CanonicalQuietNaNF32Bits : BitConverter.SingleToUInt32Bits(value);

    public static ulong CanonicalizeF64Bits(double value) =>
        double.IsNaN(value) ? CanonicalQuietNaNF64Bits : BitConverter.DoubleToUInt64Bits(value);

    public static float CanonicalizeF32(float value) =>
        BitConverter.UInt32BitsToSingle(CanonicalizeF32Bits(value));

    public static double CanonicalizeF64(double value) =>
        BitConverter.UInt64BitsToDouble(CanonicalizeF64Bits(value));

    public static ScalarValue None() => new(ScalarKind.NoneVal);
    public static ScalarValue Bool(bool value) => new(ScalarKind.BoolVal, value ? 1UL : 0UL);
    public static ScalarValue S32(int value) => new(ScalarKind.S32Val, (uint)value);
    public static ScalarValue S64(long value) => new(ScalarKind.S64Val, (ulong)value);
    public static ScalarValue U32(uint value) => new(ScalarKind.U32Val, value);
    public static ScalarValue U64(ulong value) => new(ScalarKind.U64Val, value);
    public static ScalarValue F32(float value) => new(ScalarKind.F32Val, CanonicalizeF32Bits(value));
    public static ScalarValue F64(double value) => new(ScalarKind.F64Val, CanonicalizeF64Bits(value));

    public static ScalarValue Str(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return new(ScalarKind.StrVal, 0, value);
    }

    public static ScalarValue Bytes(ReadOnlySpan<byte> value) =>
        new(ScalarKind.BytesVal, 0, value.ToArray());

    public bool AsBool() => Kind == ScalarKind.BoolVal ? _bits != 0 : ThrowWrongKind<bool>(ScalarKind.BoolVal);
    public int AsS32() => Kind == ScalarKind.S32Val ? (int)(uint)_bits : ThrowWrongKind<int>(ScalarKind.S32Val);
    public long AsS64() => Kind == ScalarKind.S64Val ? (long)_bits : ThrowWrongKind<long>(ScalarKind.S64Val);
    public uint AsU32() => Kind == ScalarKind.U32Val ? (uint)_bits : ThrowWrongKind<uint>(ScalarKind.U32Val);
    public ulong AsU64() => Kind == ScalarKind.U64Val ? _bits : ThrowWrongKind<ulong>(ScalarKind.U64Val);
    public uint AsCanonicalF32Bits() => Kind == ScalarKind.F32Val ? (uint)_bits : ThrowWrongKind<uint>(ScalarKind.F32Val);
    public ulong AsCanonicalF64Bits() => Kind == ScalarKind.F64Val ? _bits : ThrowWrongKind<ulong>(ScalarKind.F64Val);
    public float AsF32() => BitConverter.UInt32BitsToSingle(AsCanonicalF32Bits());
    public double AsF64() => BitConverter.UInt64BitsToDouble(AsCanonicalF64Bits());
    public string AsStr() => Kind == ScalarKind.StrVal ? (string)_refPayload! : ThrowWrongKind<string>(ScalarKind.StrVal);
    public ReadOnlySpan<byte> AsBytes() => Kind == ScalarKind.BytesVal ? (byte[])_refPayload! : ThrowWrongKind<byte[]>(ScalarKind.BytesVal);

    private T ThrowWrongKind<T>(ScalarKind expected) =>
        throw new InvalidOperationException($"Expected scalar kind {expected}, but found {Kind}.");

    public bool Equals(ScalarValue other)
    {
        if (Kind != other.Kind) return false;
        return Kind switch
        {
            ScalarKind.NoneVal => true,
            ScalarKind.StrVal => string.Equals((string)_refPayload!, (string)other._refPayload!, StringComparison.Ordinal),
            ScalarKind.BytesVal => ((byte[])_refPayload!).AsSpan().SequenceEqual((byte[])other._refPayload!),
            _ => _bits == other._bits,
        };
    }

    public override bool Equals(object? obj) => obj is ScalarValue other && Equals(other);

    public override int GetHashCode() => Kind switch
    {
        ScalarKind.NoneVal => HashCode.Combine(Kind),
        ScalarKind.StrVal => HashCode.Combine(Kind, (string)_refPayload!),
        ScalarKind.BytesVal => HashCode.Combine(Kind, ((byte[])_refPayload!).Length),
        _ => HashCode.Combine(Kind, _bits),
    };

    public static bool operator ==(ScalarValue left, ScalarValue right) => left.Equals(right);
    public static bool operator !=(ScalarValue left, ScalarValue right) => !left.Equals(right);
}

/// <summary>
/// Key-value field inside a mapping node, matching WIT <c>record field-entry</c>.
/// </summary>
public readonly record struct FieldEntry(string Key, uint NodeIndex);

/// <summary>
/// Tagged union entry matching WIT <c>record tagged-entry</c>.
/// </summary>
public readonly record struct TaggedEntry(string Tag, uint? PayloadIndex);

/// <summary>
/// Discriminant for <see cref="ValueNode"/>, matching WIT <c>variant value-node</c>.
/// </summary>
public enum ValueNodeKind : byte
{
    Scalar = 0,
    Sequence = 1,
    Mapping = 2,
    Tagged = 3,
}

/// <summary>
/// A single node in a flat, acyclic structured value arena (<c>variant value-node</c>).
/// </summary>
public sealed class ValueNode : IEquatable<ValueNode>
{
    public ValueNodeKind Kind { get; }
    private readonly ScalarValue _scalar;
    private readonly uint[]? _sequence;
    private readonly FieldEntry[]? _mapping;
    private readonly TaggedEntry _tagged;

    private ValueNode(
        ValueNodeKind kind,
        ScalarValue scalar = default,
        uint[]? sequence = null,
        FieldEntry[]? mapping = null,
        TaggedEntry tagged = default)
    {
        Kind = kind;
        _scalar = scalar;
        _sequence = sequence;
        _mapping = mapping;
        _tagged = tagged;
    }

    public static ValueNode Scalar(ScalarValue value) => new(ValueNodeKind.Scalar, scalar: value);

    public static ValueNode Sequence(IEnumerable<uint> childIndices)
    {
        ArgumentNullException.ThrowIfNull(childIndices);
        return new(ValueNodeKind.Sequence, sequence: childIndices.ToArray());
    }

    public static ValueNode Mapping(IEnumerable<FieldEntry> entries)
    {
        ArgumentNullException.ThrowIfNull(entries);
        return new(ValueNodeKind.Mapping, mapping: entries.ToArray());
    }

    public static ValueNode Tagged(string tag, uint? payloadIndex = null)
    {
        ArgumentNullException.ThrowIfNull(tag);
        return new(ValueNodeKind.Tagged, tagged: new TaggedEntry(tag, payloadIndex));
    }

    public ScalarValue AsScalar() => Kind == ValueNodeKind.Scalar ? _scalar : throw WrongKind(ValueNodeKind.Scalar);
    public ReadOnlySpan<uint> AsSequence() => Kind == ValueNodeKind.Sequence ? _sequence : throw WrongKind(ValueNodeKind.Sequence);
    public ReadOnlySpan<FieldEntry> AsMapping() => Kind == ValueNodeKind.Mapping ? _mapping : throw WrongKind(ValueNodeKind.Mapping);
    public TaggedEntry AsTagged() => Kind == ValueNodeKind.Tagged ? _tagged : throw WrongKind(ValueNodeKind.Tagged);

    private InvalidOperationException WrongKind(ValueNodeKind expected) =>
        new($"Expected ValueNode kind {expected}, but found {Kind}.");

    public bool Equals(ValueNode? other)
    {
        if (ReferenceEquals(this, other)) return true;
        if (other is null || Kind != other.Kind) return false;
        return Kind switch
        {
            ValueNodeKind.Scalar => _scalar.Equals(other._scalar),
            ValueNodeKind.Sequence => _sequence.AsSpan().SequenceEqual(other._sequence),
            ValueNodeKind.Mapping => _mapping.AsSpan().SequenceEqual(other._mapping),
            ValueNodeKind.Tagged => _tagged.Equals(other._tagged),
            _ => false,
        };
    }

    public override bool Equals(object? obj) => obj is ValueNode other && Equals(other);
    public override int GetHashCode() => HashCode.Combine(Kind);
}

/// <summary>
/// Exception thrown when a <see cref="StructuredValue"/> violates canonical DAG or key-ordering invariants.
/// </summary>
public sealed class StructuredValueValidationException(string message) : Exception(message);

/// <summary>
/// A structured value tree laid out as a contiguous forward-indexed node arena (root at <c>Nodes[0]</c>),
/// matching WIT <c>record structured-value { nodes: list&lt;value-node&gt; }</c>.
/// </summary>
public sealed partial class StructuredValue : IEquatable<StructuredValue>
{
    private readonly ValueNode[] _nodes;

    public static StructuredValue Empty { get; } = new([]);

    public IReadOnlyList<ValueNode> Nodes => _nodes;

    public bool IsEmpty => _nodes.Length == 0;

    public StructuredValue(IEnumerable<ValueNode> nodes, uint maxArenaNodes = 65_536, bool validate = true)
    {
        ArgumentNullException.ThrowIfNull(nodes);
        _nodes = nodes is ValueNode[] arr ? [.. arr] : nodes.ToArray();
        if (validate)
        {
            ValidateCanonical(maxArenaNodes);
        }
    }

    public static StructuredValue FromScalar(ScalarValue scalar) =>
        new([ValueNode.Scalar(scalar)], validate: false);

    public static int CompareUtf8Keys(string left, string right)
    {
        byte[] leftBytes = Encoding.UTF8.GetBytes(left);
        byte[] rightBytes = Encoding.UTF8.GetBytes(right);
        return leftBytes.AsSpan().SequenceCompareTo(rightBytes);
    }

    /// <summary>
    /// Validates all canonical invariants required by the architecture specification:
    /// node count cap, valid UTF-8 strings, forward topological ordering (<c>child &gt; parent</c>),
    /// strict tree reachability (each non-root node referenced exactly once), and sorted unique map keys.
    /// </summary>
    public void ValidateCanonical(uint maxArenaNodes = 65_536)
    {
        if (_nodes.Length == 0)
        {
            return;
        }

        if ((uint)_nodes.Length > maxArenaNodes)
        {
            throw new StructuredValueValidationException(
                $"StructuredValue node count {_nodes.Length} exceeds maximum {maxArenaNodes}.");
        }

        var refCounts = new int[_nodes.Length];
        refCounts[0] = 1;

        for (int i = 0; i < _nodes.Length; i++)
        {
            ValueNode node = _nodes[i] ?? throw new StructuredValueValidationException($"Null node at index {i}.");
            uint parentIndex = (uint)i;

            switch (node.Kind)
            {
                case ValueNodeKind.Scalar:
                    ScalarValue scalar = node.AsScalar();
                    if (scalar.Kind == ScalarKind.StrVal)
                    {
                        EnsureValidUnicode(scalar.AsStr(), $"scalar string at node {i}");
                    }
                    break;

                case ValueNodeKind.Sequence:
                    foreach (uint child in node.AsSequence())
                    {
                        RecordChildRef(parentIndex, child, refCounts);
                    }
                    break;

                case ValueNodeKind.Mapping:
                    ReadOnlySpan<FieldEntry> entries = node.AsMapping();
                    for (int k = 0; k < entries.Length; k++)
                    {
                        FieldEntry entry = entries[k];
                        if (entry.Key is null)
                        {
                            throw new StructuredValueValidationException($"Null map key in node {i}.");
                        }
                        EnsureValidUnicode(entry.Key, $"map key in node {i}");
                        if (k > 0 && CompareUtf8Keys(entries[k - 1].Key, entry.Key) >= 0)
                        {
                            throw new StructuredValueValidationException(
                                $"Mapping keys at node {i} must be strictly sorted and unique in UTF-8 order ('{entries[k - 1].Key}' vs '{entry.Key}').");
                        }
                        RecordChildRef(parentIndex, entry.NodeIndex, refCounts);
                    }
                    break;

                case ValueNodeKind.Tagged:
                    TaggedEntry tagged = node.AsTagged();
                    EnsureValidUnicode(tagged.Tag, $"variant tag at node {i}");
                    if (tagged.PayloadIndex is uint payloadIdx)
                    {
                        RecordChildRef(parentIndex, payloadIdx, refCounts);
                    }
                    break;
            }
        }

        for (int i = 0; i < refCounts.Length; i++)
        {
            if (refCounts[i] != 1)
            {
                throw new StructuredValueValidationException(
                    $"Canonical tree violation at node {i}: expected reference count 1, actual {refCounts[i]}.");
            }
        }
    }

    private void RecordChildRef(uint parentIndex, uint childIndex, int[] refCounts)
    {
        if (childIndex <= parentIndex)
        {
            throw new StructuredValueValidationException(
                $"Topological order violation: node {parentIndex} references child {childIndex} (must satisfy child > parent).");
        }

        if (childIndex >= (uint)_nodes.Length)
        {
            throw new StructuredValueValidationException(
                $"Out-of-bounds child reference: node {parentIndex} references child {childIndex} (arena length {_nodes.Length}).");
        }

        refCounts[childIndex]++;
        if (refCounts[childIndex] > 1)
        {
            throw new StructuredValueValidationException(
                $"Aliasing violation: node {childIndex} is referenced multiple times.");
        }
    }

    private static void EnsureValidUnicode(string text, string context)
    {
        if (! text.EnumerateRunes().All(_ => true))
        {
            throw new StructuredValueValidationException($"Invalid Unicode string in {context}.");
        }

        // Reject lone UTF-16 surrogates explicitly (EnumerateRunes replaces invalid surrogates with U+FFFD).
        for (int i = 0; i < text.Length; i++)
        {
            if (char.IsSurrogate(text[i]))
            {
                if (!char.IsHighSurrogate(text[i]) || i + 1 >= text.Length || !char.IsLowSurrogate(text[i + 1]))
                {
                    throw new StructuredValueValidationException($"Lone UTF-16 surrogate in {context}.");
                }
                i++;
            }
        }
    }

    public bool Equals(StructuredValue? other)
    {
        if (ReferenceEquals(this, other)) return true;
        return other is not null && _nodes.AsSpan().SequenceEqual(other._nodes);
    }

    public override bool Equals(object? obj) => obj is StructuredValue other && Equals(other);
    public override int GetHashCode() => _nodes.Length;
}

/// <summary>
/// Ergonomic builder that constructs a canonical forward-indexed <see cref="StructuredValue"/>
/// (root at index 0, children strictly following parents, map keys automatically sorted in UTF-8 order).
/// </summary>
public sealed class StructuredValueBuilder
{
    internal abstract record BuilderNode;
    private sealed record ScalarBuilderNode(ScalarValue Value) : BuilderNode;
    private sealed record SequenceBuilderNode(IReadOnlyList<BuilderNode> Items) : BuilderNode;
    private sealed record MappingBuilderNode(IReadOnlyList<(string Key, BuilderNode Value)> Entries) : BuilderNode;
    private sealed record TaggedBuilderNode(string Tag, BuilderNode? Payload) : BuilderNode;

    public static ValueTree Scalar(ScalarValue value) => new(new ScalarBuilderNode(value));
    public static ValueTree None() => Scalar(ScalarValue.None());
    public static ValueTree Bool(bool value) => Scalar(ScalarValue.Bool(value));
    public static ValueTree S32(int value) => Scalar(ScalarValue.S32(value));
    public static ValueTree S64(long value) => Scalar(ScalarValue.S64(value));
    public static ValueTree U32(uint value) => Scalar(ScalarValue.U32(value));
    public static ValueTree U64(ulong value) => Scalar(ScalarValue.U64(value));
    public static ValueTree F32(float value) => Scalar(ScalarValue.F32(value));
    public static ValueTree F64(double value) => Scalar(ScalarValue.F64(value));
    public static ValueTree Str(string value) => Scalar(ScalarValue.Str(value));
    public static ValueTree Bytes(ReadOnlySpan<byte> value) => Scalar(ScalarValue.Bytes(value));

    public static ValueTree Sequence(params ReadOnlySpan<ValueTree> items)
    {
        var list = new BuilderNode[items.Length];
        for (int i = 0; i < items.Length; i++)
        {
            list[i] = items[i].Node;
        }
        return new ValueTree(new SequenceBuilderNode(list));
    }

    public static ValueTree Map(params ReadOnlySpan<(string Key, ValueTree Value)> entries)
    {
        var list = new (string Key, BuilderNode Value)[entries.Length];
        for (int i = 0; i < entries.Length; i++)
        {
            list[i] = (entries[i].Key, entries[i].Value.Node);
        }
        Array.Sort(list, static (a, b) => StructuredValue.CompareUtf8Keys(a.Key, b.Key));
        return new ValueTree(new MappingBuilderNode(list));
    }

    public static ValueTree Tagged(string tag, ValueTree? payload = null) =>
        new(new TaggedBuilderNode(tag, payload?.Node));

    public readonly struct ValueTree
    {
        internal BuilderNode Node { get; }
        internal ValueTree(BuilderNode node) => Node = node;

        public StructuredValue Build(uint maxArenaNodes = 65_536)
        {
            var nodes = new List<ValueNode>();
            EmitPreOrder(Node, nodes);
            return new StructuredValue(nodes, maxArenaNodes, validate: true);
        }
    }

    private static uint EmitPreOrder(BuilderNode current, List<ValueNode> output)
    {
        uint myIndex = (uint)output.Count;
        // Reserve slot so parent index is always strictly less than any descendant index.
        output.Add(null!);

        switch (current)
        {
            case ScalarBuilderNode scalar:
                output[(int)myIndex] = ValueNode.Scalar(scalar.Value);
                break;

            case SequenceBuilderNode seq:
                var childIndices = new uint[seq.Items.Count];
                for (int i = 0; i < seq.Items.Count; i++)
                {
                    childIndices[i] = EmitPreOrder(seq.Items[i], output);
                }
                output[(int)myIndex] = ValueNode.Sequence(childIndices);
                break;

            case MappingBuilderNode map:
                var fields = new FieldEntry[map.Entries.Count];
                for (int i = 0; i < map.Entries.Count; i++)
                {
                    uint valIdx = EmitPreOrder(map.Entries[i].Value, output);
                    fields[i] = new FieldEntry(map.Entries[i].Key, valIdx);
                }
                output[(int)myIndex] = ValueNode.Mapping(fields);
                break;

            case TaggedBuilderNode tagged:
                uint? payloadIdx = tagged.Payload is not null ? EmitPreOrder(tagged.Payload, output) : null;
                output[(int)myIndex] = ValueNode.Tagged(tagged.Tag, payloadIdx);
                break;
        }

        return myIndex;
    }
}
