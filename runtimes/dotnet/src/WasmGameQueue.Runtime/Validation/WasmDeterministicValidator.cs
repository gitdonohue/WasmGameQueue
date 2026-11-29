using System.Text;
using WasmGameQueue.Protocol;

namespace WasmGameQueue.Runtime.Validation;

/// <summary>
/// Pre-instantiation binary inspector enforcing WasmGameQueue's deterministic WebAssembly subset
/// (zero ambient/WASI imports, no shared memories, no memory64).
/// </summary>
public static class WasmDeterministicValidator
{
    private static ReadOnlySpan<byte> WasmMagic => "\0asm"u8;

    /// <summary>Core WebAssembly 1.0 binary version (<c>0x01 0x00 0x00 0x00</c>).</summary>
    private static ReadOnlySpan<byte> CoreVersion => [0x01, 0x00, 0x00, 0x00];

    /// <summary>WebAssembly Component Model binary version/layer (<c>0x0d 0x00 0x01 0x00</c>).</summary>
    private static ReadOnlySpan<byte> ComponentVersion => [0x0d, 0x00, 0x01, 0x00];

    public static bool TryValidate(ReadOnlySpan<byte> wasmBytes, out LifecycleFailure? failure)
    {
        if (wasmBytes.Length < 8 || !wasmBytes[..4].SequenceEqual(WasmMagic))
        {
            failure = new LifecycleFailure("InvalidWasmMagic", "Binary does not start with the \\0asm WebAssembly header.");
            return false;
        }

        ReadOnlySpan<byte> version = wasmBytes[4..8];
        if (version.SequenceEqual(ComponentVersion))
        {
            return ValidateComponentSections(wasmBytes[8..], isRootComponent: true, out failure);
        }

        if (version.SequenceEqual(CoreVersion))
        {
            return ValidateCoreModuleSections(wasmBytes[8..], checkImports: true, out failure);
        }

        failure = new LifecycleFailure(
            "UnsupportedWasmHeaderVersion",
            $"Unsupported WebAssembly header version bytes: {Convert.ToHexStringLower(version)}.");
        return false;
    }

    private static bool ValidateComponentSections(
        ReadOnlySpan<byte> body,
        bool isRootComponent,
        out LifecycleFailure? failure)
    {
        failure = null;
        int offset = 0;
        while (offset < body.Length)
        {
            byte sectionId = body[offset++];
            if (!TryReadLeb128U32(body, ref offset, out uint sectionSize) ||
                offset + (int)sectionSize > body.Length ||
                (int)sectionSize < 0)
            {
                failure = new LifecycleFailure("MalformedComponentBinary", "Invalid section bounds in WebAssembly Component.");
                return false;
            }

            ReadOnlySpan<byte> sectionPayload = body.Slice(offset, (int)sectionSize);
            offset += (int)sectionSize;

            switch (sectionId)
            {
                case 1: // Embedded Core Module section (internal core imports are wired only within the component; host imports are gated at root section 10)
                    if (sectionPayload.Length < 8 ||
                        !sectionPayload[..4].SequenceEqual(WasmMagic) ||
                        !sectionPayload[4..8].SequenceEqual(CoreVersion) ||
                        !ValidateCoreModuleSections(sectionPayload[8..], checkImports: false, out failure))
                    {
                        failure ??= new LifecycleFailure("MalformedWasmBinary", "Invalid embedded core WebAssembly module.");
                        return false;
                    }
                    break;

                case 4: // Nested Component section (may declare internal sub-component imports satisfied by composition)
                    if (sectionPayload.Length < 8 ||
                        !sectionPayload[..4].SequenceEqual(WasmMagic) ||
                        !sectionPayload[4..8].SequenceEqual(ComponentVersion) ||
                        !ValidateComponentSections(sectionPayload[8..], isRootComponent: false, out failure))
                    {
                        failure ??= new LifecycleFailure("MalformedComponentBinary", "Invalid nested WebAssembly Component.");
                        return false;
                    }
                    break;

                case 10 when isRootComponent: // Root Component Import section (only pure type-only wasm-game-queue:core/types is permitted)
                {
                    if (!ValidateRootComponentImports(sectionPayload, out failure))
                    {
                        return false;
                    }
                    break;
                }
            }
        }

        failure = null;
        return true;
    }

    private static bool ValidateCoreModuleSections(
        ReadOnlySpan<byte> body,
        bool checkImports,
        out LifecycleFailure? failure)
    {
        int offset = 0;
        while (offset < body.Length)
        {
            byte sectionId = body[offset++];
            if (!TryReadLeb128U32(body, ref offset, out uint sectionSize) ||
                offset + (int)sectionSize > body.Length ||
                (int)sectionSize < 0)
            {
                failure = new LifecycleFailure("MalformedWasmBinary", "Invalid section bounds in core WebAssembly module.");
                return false;
            }

            ReadOnlySpan<byte> section = body.Slice(offset, (int)sectionSize);
            offset += (int)sectionSize;

            switch (sectionId)
            {
                case 2 when checkImports: // Import section (standalone core modules only)
                    if (!ValidateCoreImports(section, out failure))
                    {
                        return false;
                    }
                    break;

                case 5: // Memory section
                    if (!ValidateCoreMemories(section, out failure))
                    {
                        return false;
                    }
                    break;
            }
        }

        failure = null;
        return true;
    }

    private static bool ValidateCoreImports(ReadOnlySpan<byte> section, out LifecycleFailure? failure)
    {
        int offset = 0;
        if (!TryReadLeb128U32(section, ref offset, out uint count))
        {
            failure = new LifecycleFailure("MalformedWasmBinary", "Invalid core import count.");
            return false;
        }

        for (uint i = 0; i < count; i++)
        {
            if (!TryReadUtf8Name(section, ref offset, out string moduleName) ||
                !TryReadUtf8Name(section, ref offset, out string fieldName) ||
                offset >= section.Length)
            {
                failure = new LifecycleFailure("MalformedWasmBinary", "Invalid core import entry.");
                return false;
            }

            if (IsForbiddenAmbientNamespace(moduleName))
            {
                failure = new LifecycleFailure(
                    "ForbiddenWasiImport",
                    $"Forbidden ambient/WASI import '{moduleName}::{fieldName}'.");
                return false;
            }

            byte descKind = section[offset++];
            switch (descKind)
            {
                case 0x00: // func type index
                    if (!TryReadLeb128U32(section, ref offset, out _))
                    {
                        failure = new LifecycleFailure("MalformedWasmBinary", "Invalid func import index.");
                        return false;
                    }
                    break;

                case 0x01: // table type: reftype + limits
                    if (offset >= section.Length)
                    {
                        failure = new LifecycleFailure("MalformedWasmBinary", "Invalid table import.");
                        return false;
                    }
                    offset++; // skip reftype
                    if (!SkipLimits(section, ref offset, allowShared: false, out failure))
                    {
                        return false;
                    }
                    break;

                case 0x02: // mem type: limits
                    if (!SkipLimits(section, ref offset, allowShared: false, out failure))
                    {
                        return false;
                    }
                    break;

                case 0x03: // global type: valtype + mut
                    offset += 2;
                    if (offset > section.Length)
                    {
                        failure = new LifecycleFailure("MalformedWasmBinary", "Invalid global import.");
                        return false;
                    }
                    break;

                default:
                    // Stop deep-scanning unfamiliar import descriptor tags; Wasmtime engine validation handles the rest.
                    failure = null;
                    return true;
            }
        }

        failure = null;
        return true;
    }

    private static bool ValidateCoreMemories(ReadOnlySpan<byte> section, out LifecycleFailure? failure)
    {
        int offset = 0;
        if (!TryReadLeb128U32(section, ref offset, out uint count))
        {
            failure = new LifecycleFailure("MalformedWasmBinary", "Invalid memory count.");
            return false;
        }

        for (uint i = 0; i < count; i++)
        {
            if (!SkipLimits(section, ref offset, allowShared: false, out failure))
            {
                return false;
            }
        }

        failure = null;
        return true;
    }

    private static bool SkipLimits(
        ReadOnlySpan<byte> section,
        ref int offset,
        bool allowShared,
        out LifecycleFailure? failure)
    {
        if (!TryReadLeb128U32(section, ref offset, out uint flags))
        {
            failure = new LifecycleFailure("MalformedWasmBinary", "Invalid limits flags.");
            return false;
        }

        bool isShared = (flags & 0x02u) != 0;
        bool isMemory64 = (flags & 0x04u) != 0;

        if (!allowShared && isShared)
        {
            failure = new LifecycleFailure(
                "ForbiddenSharedMemory",
                "Shared linear memory (WASM threads) is prohibited in deterministic execution.");
            return false;
        }

        if (isMemory64)
        {
            failure = new LifecycleFailure(
                "ForbiddenMemory64",
                "64-bit linear memory (memory64) is outside the deterministic execution profile.");
            return false;
        }

        if (!TryReadLeb128U32(section, ref offset, out _))
        {
            failure = new LifecycleFailure("MalformedWasmBinary", "Invalid limits minimum.");
            return false;
        }

        if ((flags & 0x01u) != 0 && !TryReadLeb128U32(section, ref offset, out _))
        {
            failure = new LifecycleFailure("MalformedWasmBinary", "Invalid limits maximum.");
            return false;
        }

        failure = null;
        return true;
    }

    private static bool IsForbiddenAmbientNamespace(string moduleName) =>
        moduleName.StartsWith("wasi:", StringComparison.OrdinalIgnoreCase) ||
        moduleName.Equals("wasi_snapshot_preview1", StringComparison.OrdinalIgnoreCase) ||
        moduleName.Equals("wasi_unstable", StringComparison.OrdinalIgnoreCase);

    private static bool ValidateRootComponentImports(ReadOnlySpan<byte> sectionPayload, out LifecycleFailure? failure)
    {
        int impOffset = 0;
        if (!TryReadLeb128U32(sectionPayload, ref impOffset, out uint importCount))
        {
            failure = new LifecycleFailure("MalformedComponentBinary", "Invalid component import count.");
            return false;
        }

        if (importCount == 0)
        {
            failure = null;
            return true;
        }

        // wit-component emits a single pure type-only instance import for `use types.{...}`:
        // `wasm-game-queue:core/types@0.1.0` (contains zero host functions). Any other import is forbidden.
        if (importCount == 1)
        {
            string? importName = TryPeekComponentExternName(sectionPayload, ref impOffset);
            if (importName is "wasm-game-queue:core/types@0.1.0" or "wasm-game-queue:core/types")
            {
                failure = null;
                return true;
            }

            failure = new LifecycleFailure(
                "ForbiddenHostImport",
                $"Guest component declares forbidden host import '{importName ?? "<unknown>"}'; game-component world permits zero host function imports.");
            return false;
        }

        string firstImportName = TryPeekComponentExternName(sectionPayload, ref impOffset) ?? "<unknown>";
        failure = new LifecycleFailure(
            "ForbiddenHostImport",
            $"Guest component declares {importCount} host imports (first: '{firstImportName}'); game-component world permits zero host function imports.");
        return false;
    }

    private static string? TryPeekComponentExternName(ReadOnlySpan<byte> span, ref int offset)
    {
        if (offset >= span.Length) return null;
        byte discriminant = span[offset++];
        if (discriminant is not (0x00 or 0x01)) return null;
        return TryReadUtf8Name(span, ref offset, out string name) ? name : null;
    }

    private static bool TryReadUtf8Name(ReadOnlySpan<byte> span, ref int offset, out string value)
    {
        value = string.Empty;
        if (!TryReadLeb128U32(span, ref offset, out uint len) || offset + (int)len > span.Length || (int)len < 0)
        {
            return false;
        }

        value = Encoding.UTF8.GetString(span.Slice(offset, (int)len));
        offset += (int)len;
        return true;
    }

    private static bool TryReadLeb128U32(ReadOnlySpan<byte> span, ref int offset, out uint result)
    {
        result = 0;
        int shift = 0;
        for (int i = 0; i < 5; i++)
        {
            if (offset >= span.Length)
            {
                return false;
            }

            byte b = span[offset++];
            result |= (uint)(b & 0x7F) << shift;
            if ((b & 0x80) == 0)
            {
                return true;
            }
            shift += 7;
        }

        return false;
    }
}
