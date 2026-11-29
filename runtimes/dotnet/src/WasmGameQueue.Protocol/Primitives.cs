using System.Buffers.Binary;
using System.Security.Cryptography;

namespace WasmGameQueue.Protocol;

/// <summary>
/// A 256-bit SHA-256 digest stored inline as four little-endian 64-bit words,
/// matching WIT <c>record sha256-digest { w0: u64, w1: u64, w2: u64, w3: u64 }</c>.
/// </summary>
public readonly record struct Sha256Digest(ulong W0, ulong W1, ulong W2, ulong W3) : IComparable<Sha256Digest>
{
    public const int ByteLength = 32;

    public static Sha256Digest Zero => default;

    public static Sha256Digest FromBytes(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length != ByteLength)
        {
            throw new ArgumentException($"SHA-256 digest must be exactly {ByteLength} bytes.", nameof(bytes));
        }

        return new Sha256Digest(
            BinaryPrimitives.ReadUInt64LittleEndian(bytes[0..8]),
            BinaryPrimitives.ReadUInt64LittleEndian(bytes[8..16]),
            BinaryPrimitives.ReadUInt64LittleEndian(bytes[16..24]),
            BinaryPrimitives.ReadUInt64LittleEndian(bytes[24..32]));
    }

    public static Sha256Digest Compute(ReadOnlySpan<byte> data)
    {
        Span<byte> hash = stackalloc byte[ByteLength];
        SHA256.HashData(data, hash);
        return FromBytes(hash);
    }

    public void WriteBytes(Span<byte> destination)
    {
        if (destination.Length < ByteLength)
        {
            throw new ArgumentException($"Destination must be at least {ByteLength} bytes.", nameof(destination));
        }

        BinaryPrimitives.WriteUInt64LittleEndian(destination[0..8], W0);
        BinaryPrimitives.WriteUInt64LittleEndian(destination[8..16], W1);
        BinaryPrimitives.WriteUInt64LittleEndian(destination[16..24], W2);
        BinaryPrimitives.WriteUInt64LittleEndian(destination[24..32], W3);
    }

    public byte[] ToByteArray()
    {
        var bytes = new byte[ByteLength];
        WriteBytes(bytes);
        return bytes;
    }

    public string ToHex()
    {
        Span<byte> bytes = stackalloc byte[ByteLength];
        WriteBytes(bytes);
        return Convert.ToHexStringLower(bytes);
    }

    public static Sha256Digest ParseHex(ReadOnlySpan<char> hex)
    {
        if (hex.Length != ByteLength * 2)
        {
            throw new FormatException($"Expected {ByteLength * 2} hex characters for SHA-256 digest.");
        }

        Span<byte> bytes = stackalloc byte[ByteLength];
        if (Convert.FromHexString(hex, bytes, out _, out _) != System.Buffers.OperationStatus.Done)
        {
            throw new FormatException("Invalid hexadecimal SHA-256 digest.");
        }

        return FromBytes(bytes);
    }

    public int CompareTo(Sha256Digest other)
    {
        Span<byte> left = stackalloc byte[ByteLength];
        Span<byte> right = stackalloc byte[ByteLength];
        WriteBytes(left);
        other.WriteBytes(right);
        return left.SequenceCompareTo(right);
    }

    public override string ToString() => ToHex();
}

/// <summary>
/// Semantic version identifier matching WIT <c>record semver</c>.
/// </summary>
public readonly record struct SemVer(uint Major, uint Minor, uint Patch) : IComparable<SemVer>
{
    public int CompareTo(SemVer other)
    {
        int cmp = Major.CompareTo(other.Major);
        if (cmp != 0) return cmp;
        cmp = Minor.CompareTo(other.Minor);
        return cmp != 0 ? cmp : Patch.CompareTo(other.Patch);
    }

    public override string ToString() => $"{Major}.{Minor}.{Patch}";
}

/// <summary>
/// Deterministic logical simulation clock coordinates matching WIT <c>record logical-clock</c>.
/// </summary>
public readonly record struct LogicalClock(ulong Tick, ulong Sequence);

/// <summary>
/// Mandatory next-event horizon returned by guest logic after every state transition,
/// matching WIT <c>variant event-schedule { none-scheduled, after-ticks(u64) }</c>.
/// </summary>
public readonly record struct EventSchedule
{
    public bool IsScheduled { get; }
    public ulong DeltaTicks { get; }

    private EventSchedule(bool isScheduled, ulong deltaTicks)
    {
        IsScheduled = isScheduled;
        DeltaTicks = deltaTicks;
    }

    public static EventSchedule NoneScheduled => default;

    public static EventSchedule AfterTicks(ulong deltaTicks) => new(true, deltaTicks);

    /// <summary>
    /// Computes the absolute target tick from <paramref name="currentTick"/> using checked arithmetic.
    /// Returns <see langword="false"/> if <c>currentTick + DeltaTicks</c> overflows <see cref="ulong.MaxValue"/>.
    /// </summary>
    public bool TryResolveTargetTick(ulong currentTick, out ulong? nextEventTick)
    {
        if (!IsScheduled)
        {
            nextEventTick = null;
            return true;
        }

        if (ulong.MaxValue - currentTick < DeltaTicks)
        {
            nextEventTick = null;
            return false;
        }

        nextEventTick = currentTick + DeltaTicks;
        return true;
    }

    public override string ToString() => IsScheduled ? $"after-ticks({DeltaTicks})" : "none-scheduled";
}

/// <summary>
/// Static data application mode matching WIT <c>enum data-load-mode</c>.
/// </summary>
public enum DataLoadMode : byte
{
    ReplaceAll = 0,
    Overlay = 1,
}

/// <summary>
/// Deterministic resource and execution limits pinned per session in <c>InitSession</c>.
/// </summary>
public sealed record ExecutionProfile
{
    public const int WasmPageSizeBytes = 65_536;

    /// <summary>Maximum linear memory ceiling in 64 KiB WASM pages (default 1024 = 64 MiB).</summary>
    public uint MaxLinearMemoryPages { get; init; } = 1024;

    /// <summary>Maximum WASM table elements ceiling.</summary>
    public uint MaxTableElements { get; init; } = 16_384;

    /// <summary>Maximum node count allowed in any single <see cref="StructuredValue"/> arena.</summary>
    public uint MaxValueArenaNodes { get; init; } = 65_536;

    /// <summary>Maximum WASM execution stack size in bytes.</summary>
    public int MaxWasmStackBytes { get; init; } = 512 * 1024;

    /// <summary>Maximum consecutive <c>after-ticks(0)</c> cascades allowed at a single tick.</summary>
    public uint MaxZeroTickCascades { get; init; } = 64;

    /// <summary>Maximum autonomous <c>step-next-event</c> invocations allowed between two queue commands.</summary>
    public uint MaxEventsPerAdvance { get; init; } = 10_000;

    /// <summary>Optional deterministic WebAssembly instruction fuel cap per guest invocation.</summary>
    public ulong? FuelPerCall { get; init; } = 10_000_000;

    /// <summary>Whether deterministic fixed-width WASM <c>simd128</c> is enabled.</summary>
    public bool EnableSimd { get; init; } = true;

    public static ExecutionProfile Default { get; } = new();
}
