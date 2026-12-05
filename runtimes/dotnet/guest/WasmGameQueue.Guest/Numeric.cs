namespace WasmGameQueue.Guest;

internal static class Numeric
{
    public const ulong CanonicalNanF64Bits = 0x7ff8_0000_0000_0000;

    public static double CanonicalizeF64(double v) =>
        double.IsNaN(v) ? BitConverter.UInt64BitsToDouble(CanonicalNanF64Bits) : v;

    /// <summary>Rust-style saturating float-to-u32 cast (NaN → 0).</summary>
    public static uint SaturatingToU32(double v)
    {
        if (double.IsNaN(v) || v <= 0.0) return 0;
        if (v >= uint.MaxValue) return uint.MaxValue;
        return (uint)v;
    }

    /// <summary>Rust-style saturating float-to-i32 cast with round-half-away-from-zero.</summary>
    public static int RoundToI32(double v)
    {
        double r = Math.Round(v, MidpointRounding.AwayFromZero);
        if (double.IsNaN(r)) return 0;
        if (r >= int.MaxValue) return int.MaxValue;
        if (r <= int.MinValue) return int.MinValue;
        return (int)r;
    }

    public static uint SaturatingAdd(uint a, uint b) => (uint)Math.Min((ulong)a + b, uint.MaxValue);

    public static uint SaturatingMul(uint a, uint b) => (uint)Math.Min((ulong)a * b, uint.MaxValue);

    public static ulong SaturatingAdd(ulong a, ulong b) => ulong.MaxValue - a < b ? ulong.MaxValue : a + b;

    public static ulong SaturatingSub(ulong a, ulong b) => a > b ? a - b : 0;
}

/// <summary>Deterministic SplitMix64-seeded Xoshiro256** PRNG (zero OS entropy, snapshot-serializable).</summary>
internal sealed class DeterministicRng
{
    public ulong[] S { get; } = new ulong[4];

    public DeterministicRng(ulong seed)
    {
        ulong z = seed;
        for (int i = 0; i < 4; i++)
        {
            z = unchecked(z + 0x9e37_79b9_7f4a_7c15);
            ulong x = z;
            x = unchecked((x ^ (x >> 30)) * 0xbf58_476d_1ce4_e5b9);
            x = unchecked((x ^ (x >> 27)) * 0x94d0_49bb_1331_11eb);
            S[i] = x ^ (x >> 31);
        }
    }

    private static ulong Rotl(ulong x, int k) => (x << k) | (x >> (64 - k));

    public ulong NextU64()
    {
        ulong result = unchecked(Rotl(unchecked(S[1] * 5), 7) * 9);
        ulong t = S[1] << 17;
        S[2] ^= S[0];
        S[3] ^= S[1];
        S[1] ^= S[2];
        S[0] ^= S[3];
        S[2] ^= t;
        S[3] = Rotl(S[3], 45);
        return result;
    }

    /// <summary>Unbiased bounded integer in [0, bound).</summary>
    public int NextBounded(int bound)
    {
        if (bound <= 1) return 0;
        ulong b = (ulong)bound;
        ulong threshold = unchecked(0UL - b) % b;
        while (true)
        {
            ulong x = NextU64();
            ulong hi = Math.BigMul(x, b, out ulong lo);
            if (lo >= threshold) return (int)hi;
        }
    }

    public double NextF64Range(double min, double max)
    {
        double unit = (NextU64() >> 11) * (1.0 / (1UL << 53));
        return Numeric.CanonicalizeF64(min + unit * (max - min));
    }

    public void Shuffle<T>(IList<T> items)
    {
        for (int i = items.Count - 1; i >= 1; i--)
        {
            int j = NextBounded(i + 1);
            (items[i], items[j]) = (items[j], items[i]);
        }
    }
}
