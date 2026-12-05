using Types = GameComponentWorld.wit.Imports.wasmGameQueue.core.v0_1_0.ITypesImports;

namespace WasmGameQueue.Guest;

/// <summary>
/// Canonical state digest of a guest's structured state. Byte-identical to the host's
/// <c>CanonicalHasher.HashStructuredValue</c>, so a host can verify a snapshot's
/// <c>state-digest</c> from its <c>structured-state</c> alone.
/// </summary>
internal static class StateHash
{
    public static Types.Sha256Digest Of(Types.StructuredValue value)
    {
        var h = new Sha256();
        h.Update("WGQ-VAL\u0001"u8);
        h.UpdateU32((uint)value.nodes.Count);
        foreach (Types.ValueNode node in value.nodes)
        {
            switch (node.Tag)
            {
                case Types.ValueNode.Tags.Scalar:
                    h.UpdateByte(0);
                    WriteScalar(h, node.AsScalar);
                    break;
                case Types.ValueNode.Tags.Sequence:
                    h.UpdateByte(1);
                    uint[] seq = node.AsSequence;
                    h.UpdateU32((uint)seq.Length);
                    foreach (uint idx in seq) h.UpdateU32(idx);
                    break;
                case Types.ValueNode.Tags.Mapping:
                    h.UpdateByte(2);
                    List<Types.FieldEntry> entries = node.AsMapping;
                    h.UpdateU32((uint)entries.Count);
                    foreach (Types.FieldEntry entry in entries)
                    {
                        h.UpdateString(entry.key);
                        h.UpdateU32(entry.nodeIndex);
                    }

                    break;
                case Types.ValueNode.Tags.Tagged:
                    h.UpdateByte(3);
                    Types.TaggedEntry tagged = node.AsTagged;
                    h.UpdateString(tagged.tag);
                    if (tagged.payloadIndex is { } payload)
                    {
                        h.UpdateByte(1);
                        h.UpdateU32(payload);
                    }
                    else
                    {
                        h.UpdateByte(0);
                    }

                    break;
            }
        }

        byte[] bytes = h.Finish();
        return new Types.Sha256Digest(
            System.Buffers.Binary.BinaryPrimitives.ReadUInt64LittleEndian(bytes.AsSpan(0, 8)),
            System.Buffers.Binary.BinaryPrimitives.ReadUInt64LittleEndian(bytes.AsSpan(8, 8)),
            System.Buffers.Binary.BinaryPrimitives.ReadUInt64LittleEndian(bytes.AsSpan(16, 8)),
            System.Buffers.Binary.BinaryPrimitives.ReadUInt64LittleEndian(bytes.AsSpan(24, 8)));
    }

    private static void WriteScalar(Sha256 h, Types.ScalarValue scalar)
    {
        switch (scalar.Tag)
        {
            case Types.ScalarValue.Tags.NoneVal:
                h.UpdateByte(0);
                break;
            case Types.ScalarValue.Tags.BoolVal:
                h.UpdateByte(1);
                h.UpdateByte(scalar.AsBoolVal ? (byte)1 : (byte)0);
                break;
            case Types.ScalarValue.Tags.S32Val:
                h.UpdateByte(2);
                h.UpdateU32(unchecked((uint)scalar.AsS32Val));
                break;
            case Types.ScalarValue.Tags.S64Val:
                h.UpdateByte(3);
                h.UpdateU64(unchecked((ulong)scalar.AsS64Val));
                break;
            case Types.ScalarValue.Tags.U32Val:
                h.UpdateByte(4);
                h.UpdateU32(scalar.AsU32Val);
                break;
            case Types.ScalarValue.Tags.U64Val:
                h.UpdateByte(5);
                h.UpdateU64(scalar.AsU64Val);
                break;
            case Types.ScalarValue.Tags.F32Val:
                h.UpdateByte(6);
                h.UpdateU32(BitConverter.SingleToUInt32Bits(scalar.AsF32Val));
                break;
            case Types.ScalarValue.Tags.F64Val:
                h.UpdateByte(7);
                h.UpdateU64(BitConverter.DoubleToUInt64Bits(scalar.AsF64Val));
                break;
            case Types.ScalarValue.Tags.StrVal:
                h.UpdateByte(8);
                h.UpdateString(scalar.AsStrVal);
                break;
            case Types.ScalarValue.Tags.BytesVal:
                h.UpdateByte(9);
                byte[] b = scalar.AsBytesVal;
                h.UpdateU32((uint)b.Length);
                h.Update(b);
                break;
        }
    }
}
