namespace TermFarm.Cli;

public sealed record TermFarmCliOptions(
    string? SaveFilePath,
    bool StartFresh = false,
    ulong InitialSeed = 20261129UL,
    bool EnableLiveClock = true)
{
    public static string DefaultSaveFilePath { get; } = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "WasmGameQueue",
        "TermFarm",
        "termfarm-session.wgqi");

    public static bool IsHelpRequested(string[] args) =>
        args.Any(a => a is "-h" or "--help" or "-?");

    public static TermFarmCliOptions Parse(string[] args)
    {
        string? savePath = DefaultSaveFilePath;
        bool startFresh = false;
        ulong seed = 20261129UL;
        bool enableLiveClock = true;

        for (int i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--new":
                    startFresh = true;
                    break;
                case "--no-save":
                    savePath = null;
                    break;
                case "--save" when i + 1 < args.Length:
                    savePath = args[++i];
                    break;
                case "--seed" when i + 1 < args.Length && ulong.TryParse(args[i + 1], out ulong parsed):
                    seed = parsed;
                    i++;
                    break;
                case "--paused":
                    enableLiveClock = false;
                    break;
            }
        }

        return new TermFarmCliOptions(savePath, startFresh, seed, enableLiveClock);
    }

    public static string UsageText => """
        TermFarm CLI — WasmGameQueue Edition (Rust WASM Component + Termina TUI)

        Usage:
          dotnet run --project examples/termfarm/frontend/dotnet/src/TermFarm.Cli/TermFarm.Cli.csproj -- [options]

        Options:
          --new            Start a fresh farm session instead of resuming the saved .wgqi queue
          --seed <u64>     Deterministic PRNG seed for a new session (default: 20261129)
          --save <path>    Custom .wgqi offline replay archive path
          --no-save        Run in memory without reading or writing a save file
          --paused         Start with the 1 Hz live clock paused
          -h, --help       Show this help text
        """;
}
