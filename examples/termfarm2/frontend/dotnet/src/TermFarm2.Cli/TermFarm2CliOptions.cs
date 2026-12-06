namespace TermFarm2.Cli;

public sealed record TermFarm2CliOptions(
    string? SaveFilePath,
    bool StartFresh = false,
    ulong InitialSeed = 20261129UL,
    bool EnableLiveClock = true,
    bool InProcessGuest = false)
{
    public static string DefaultSaveFilePath { get; } = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "WasmGameQueue",
        "TermFarm2",
        "termfarm2-session.wgqi");

    public static bool IsHelpRequested(string[] args) =>
        args.Any(a => a is "-h" or "--help" or "-?");

    public static TermFarm2CliOptions Parse(string[] args)
    {
        string? savePath = DefaultSaveFilePath;
        bool startFresh = false;
        ulong seed = 20261129UL;
        bool enableLiveClock = true;
        bool inProcessGuest = false;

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
                case "--in-process-guest":
                    inProcessGuest = true;
                    break;
            }
        }

        return new TermFarm2CliOptions(savePath, startFresh, seed, enableLiveClock, inProcessGuest);
    }

    public static string UsageText => """
        TermFarm2 CLI — WasmGameQueue Edition (C# WASM Component + Termina TUI)

        Usage:
          dotnet run --project examples/termfarm2/frontend/dotnet/src/TermFarm2.Cli/TermFarm2.Cli.csproj -- [options]

        Options:
          --new            Start a fresh farm session instead of resuming the saved .wgqi queue
          --seed <u64>     Deterministic PRNG seed for a new session (default: 20261129)
          --save <path>    Custom .wgqi offline replay archive path
          --no-save        Run in memory without reading or writing a save file
          --paused         Start with the 1 Hz live clock paused
          --in-process-guest
                           Debug: run the C# game logic in-process instead of the WASM sandbox,
                           so breakpoints in gamelogic/logic are hit (server validation stays sandboxed)
          -h, --help       Show this help text
        """;
}
