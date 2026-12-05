using System.Runtime.CompilerServices;
using System.Text;

namespace WasmGameQueue.Guest;

/// <summary>
/// Interpolated-string handler that formats integers with a hand-written decimal loop.
/// The default <c>uint.ToString()</c>/culture-aware number formatting path does not terminate
/// under NativeAOT-LLVM for wasi-wasm, so guest messages never go through it.
/// </summary>
[InterpolatedStringHandler]
internal ref struct MsgHandler
{
    private readonly StringBuilder _sb;

    public MsgHandler(int literalLength, int formattedCount)
    {
        _sb = new StringBuilder(literalLength + formattedCount * 8);
    }

    public void AppendLiteral(string s) => _sb.Append(s);

    public void AppendFormatted(string? s) => _sb.Append(s);

    public void AppendFormatted(uint v) => AppendDecimal(v);

    public void AppendFormatted(ulong v) => AppendDecimal(v);

    public void AppendFormatted(int v)
    {
        if (v < 0)
        {
            _sb.Append('-');
            AppendDecimal((ulong)(-(long)v));
        }
        else
        {
            AppendDecimal((ulong)v);
        }
    }

    private void AppendDecimal(ulong v)
    {
        Span<char> buf = stackalloc char[20];
        int pos = buf.Length;
        do
        {
            buf[--pos] = (char)('0' + (int)(v % 10));
            v /= 10;
        }
        while (v != 0);

        for (int i = pos; i < buf.Length; i++) _sb.Append(buf[i]);
    }

    public override string ToString() => _sb.ToString();
}

internal static class Msg
{
    public static string F(MsgHandler handler) => handler.ToString();
}
