using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using TermFarm2.Cli;
using TermFarm2.Client;
using Termina.Hosting;
using Termina.Input;
using Termina.Terminal;
using Xunit;

namespace TermFarm2.Tests;

public sealed class TermFarm2CliTests
{
    [Fact]
    public async Task TerminaTui_FullGameplayLoop_AndAuthoritativeServerValidation()
    {
        var virtualTerminal = new VirtualTerminal(width: 130, height: 36);
        var virtualInput = new VirtualInputSource();

        TermFarm2Catalog catalog = TermFarm2Catalog.LoadDefault();
        var options = new TermFarm2CliOptions(
            SaveFilePath: null,
            StartFresh: true,
            InitialSeed: 20261129UL,
            EnableLiveClock: false);

        HostApplicationBuilder builder = Host.CreateApplicationBuilder();
        builder.Logging.SetMinimumLevel(LogLevel.Warning);

        builder.Services.AddSingleton<IAnsiTerminal>(virtualTerminal);
        builder.Services.AddTerminaVirtualInput(virtualInput);
        builder.Services.AddSingleton(options);
        builder.Services.AddSingleton(catalog);
        builder.Services.AddSingleton(TimeProvider.System);
        builder.Services.AddSingleton<TermFarm2SessionController>();

        builder.Services.AddTermina("/", termina =>
        {
            termina.RegisterRoute<TermFarm2TuiPage, TermFarm2TuiViewModel>("/");
        });

        using IHost host = builder.Build();
        TermFarm2SessionController session = host.Services.GetRequiredService<TermFarm2SessionController>();

        // Drive the real Termina TUI using scripted keyboard input
        Task inputDriver = Task.Run(async () =>
        {
            await Task.Delay(120);

            // 1. Buy 1 seed from market slot 1, then plant on Farm
            virtualInput.EnqueueKey(ConsoleKey.D1);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.P);
            await Task.Delay(40);

            // 2. Switch across Market [F3], warp +20m (4x [W] +5m) so any planted crop matures, then back to Farm [F1]
            virtualInput.EnqueueKey(ConsoleKey.F3);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.W);
            virtualInput.EnqueueKey(ConsoleKey.W);
            virtualInput.EnqueueKey(ConsoleKey.W);
            virtualInput.EnqueueKey(ConsoleKey.W);
            await Task.Delay(40);

            // 3. Harvest mature crop [H], view Inventory [F2], sell all crops [S]
            virtualInput.EnqueueKey(ConsoleKey.F1);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.H);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.F2);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.S);
            await Task.Delay(40);

            // 4. Switch to Queue & Server tab [F4], apply Live-Ops Overlay [O], Snapshot [C], and Server Verify [V]
            virtualInput.EnqueueKey(ConsoleKey.F4);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.O);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.C);
            await Task.Delay(40);
            virtualInput.EnqueueKey(ConsoleKey.V);
            // The NativeAOT-LLVM guest boots its managed runtime per replay, so allow more time than termfarm.
            await Task.Delay(1500);

            // 5. Quit cleanly [Q]
            virtualInput.EnqueueKey(ConsoleKey.Q);
            virtualInput.Complete();
        });

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        await host.RunAsync(cts.Token);
        await inputDriver;

        // Verify gameplay state driven purely through Termina keyboard events -> C# WASM component
        Assert.Equal(1200UL, session.DisplayTick);
        Assert.Equal(14u, session.CurrentFarm.CropCatalogSize);
        Assert.True(session.IsOverlayActive("harvest-festival"));
        Assert.Equal(0u, session.CurrentFarm.TotalCrops);
        Assert.True(session.CurrentFarm.Coins > 150u, $"Expected profit over 150 starting coins, got {session.CurrentFarm.Coins}.");
        Assert.NotNull(session.LastSnapshotDigest);

        // Verify the VirtualTerminal actually rendered the Queue & Server Validation tab + VERIFIED output
        string screen = virtualTerminal.ToString();
        Assert.Contains("termfarm2", screen);
        Assert.Contains("VERIFIED", screen);
        Assert.Contains("Harvest Festival", screen);
    }

    [Fact]
    public void CliOptions_ParsesFlagsCleanly()
    {
        TermFarm2CliOptions parsed = TermFarm2CliOptions.Parse(["--new", "--seed", "42", "--save", "custom.wgqi", "--paused"]);

        Assert.True(parsed.StartFresh);
        Assert.Equal(42UL, parsed.InitialSeed);
        Assert.Equal("custom.wgqi", parsed.SaveFilePath);
        Assert.False(parsed.EnableLiveClock);
        Assert.True(TermFarm2CliOptions.IsHelpRequested(["--help"]));
    }
}
