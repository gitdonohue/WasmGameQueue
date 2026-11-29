using TermFarm.Client;
using WasmGameQueue.Protocol;
using Xunit;

namespace TermFarm.Tests;

public sealed class TermFarmEndToEndTests
{
    private static byte[] LoadCompiledRustComponent() =>
        File.ReadAllBytes(TermFarmSessionController.ResolveDefaultWasmPath());

    [Fact]
    public void TermFarmRustComponent_BootstrapsExactTermFarmDefaults_AndSkipsIdleTicks()
    {
        using var session = new TermFarmSessionController(LoadCompiledRustComponent());
        session.StartNewSession(seed: 12345UL);

        string logDump = string.Join(" | ", session.ActivityLog.Select(a => $"{a.CommandSummary}=>{a.Status}({a.DetailMessage})"));
        Assert.True(session.ComponentInfo is not null, logDump);
        Assert.Equal("termfarm", session.ComponentInfo!.GameId);
        Assert.Equal(150u, session.CurrentFarm.Coins);
        Assert.Equal(3u, session.CurrentFarm.TotalPlots);
        Assert.Equal(13u, session.CurrentFarm.CropCatalogSize);
        Assert.Equal(3, session.CurrentFarm.MarketListings.Count);
        Assert.Equal(100u, session.CurrentFarm.NextPlotPrice);
        Assert.Equal(350u, session.CurrentFarm.ManualRotateCost);

        // Next autonomous event is the 4-hour (14,400s) market rotation!
        Assert.Equal(14_400UL, session.NextEventTick);

        int commandCountBeforeIdle = session.RecordedCommands.Count;
        // Ticking 60 real-time idle seconds makes ZERO WASM calls!
        for (int i = 0; i < 60; i++)
        {
            Assert.Empty(session.TickRealTime(1));
        }
        Assert.Equal(commandCountBeforeIdle, session.RecordedCommands.Count);
    }

    [Fact]
    public void FullFarmingLoop_BuyPlantFastForwardHarvestSellBuyPlotAndServerValidate()
    {
        using var session = new TermFarmSessionController(LoadCompiledRustComponent());
        session.StartNewSession(seed: 20261129UL);

        MarketListingView chosenSeed = session.CurrentFarm.MarketListings[0];
        uint initialCoins = session.CurrentFarm.Coins;

        // 1. Buy 2 seeds from the market
        (bool buyOk, _) = session.BuySeed(chosenSeed.Id, 2);
        Assert.True(buyOk);
        Assert.Equal(initialCoins - chosenSeed.BuyPrice * 2, session.CurrentFarm.Coins);
        Assert.Equal(2u, session.CurrentFarm.TotalSeeds);

        // 2. Plant both seeds on plots 0 and 1
        Assert.True(session.PlantSeed(chosenSeed.Id).Success);
        Assert.True(session.PlantSeed(chosenSeed.Id).Success);
        Assert.Equal(2u, session.CurrentFarm.GrowingCrops);

        // Next WASM event horizon must now equal the planted crop's exact grow_time!
        Assert.Equal(chosenSeed.GrowTimeTicks, session.NextEventTick);

        // 3. Fast-forward to crop maturity -> triggers autonomous crop.matured step-next-event!
        (ResponseEnvelope ffResp, IReadOnlyList<string> notes) = session.FastForward(chosenSeed.GrowTimeTicks);
        Assert.Single(ffResp.ScheduledSteps);
        Assert.Equal(2, notes.Count);
        Assert.Equal(2u, session.CurrentFarm.ReadyToHarvest);

        // 4. Harvest mature plots & sell all crops
        Assert.True(session.Harvest().Success);
        Assert.Equal(2u, session.CurrentFarm.TotalCrops);

        Assert.True(session.SellCrops().Success);
        Assert.Equal(0u, session.CurrentFarm.TotalCrops);
        Assert.True(session.CurrentFarm.Coins > initialCoins - chosenSeed.BuyPrice * 2);

        // 5. Fast-forward 4 hours (14,400 ticks) -> autonomous market rotation fires in 1 event step!
        (ResponseEnvelope rotResp, _) = session.FastForward(14_400);
        Assert.True(rotResp.ScheduledSteps.Count >= 1);
        Assert.Contains(
            rotResp.ScheduledSteps.SelectMany(s => s.Events),
            ev => ev.EventKind == "market.rotated");

        // 6. Apply Live-Ops Harvest Festival static data overlay mid-session (adds 🎃 pumpkin -> 14 crops!)
        Assert.True(session.ApplyHarvestFestivalOverlay().Success);
        Assert.Equal(14u, session.CurrentFarm.CropCatalogSize);

        // 7. Create WGQS Snapshot & run Authoritative Server Replay Validation!
        Sha256Digest snapDigest = session.CreateCheckpointSnapshot();
        Assert.NotEqual(Sha256Digest.Zero, snapDigest);

        ServerValidationReport validation = session.ValidateSessionOnAuthoritativeServer();
        Assert.True(validation.IsValid, validation.Summary);
        Assert.Equal(session.RollingTranscriptDigest, validation.ServerTranscriptDigest);
        Assert.Equal(validation.ClientStateDigest, validation.ServerStateDigest);

        // 8. Export & reload portable WGQI replay archive into a brand-new controller
        byte[] archive = session.ExportPortableReplayArchive();
        using var reloaded = new TermFarmSessionController(LoadCompiledRustComponent());
        reloaded.LoadPortableReplayArchive(archive);
        Assert.Equal(session.CurrentFarm.Coins, reloaded.CurrentFarm.Coins);
        Assert.Equal(14u, reloaded.CurrentFarm.CropCatalogSize);
    }

    [Fact]
    public void PlotPricing_ManualMarketRotate_AndRuleRejections_MatchTermFarmSemantics()
    {
        using var session = new TermFarmSessionController(LoadCompiledRustComponent());
        session.StartNewSession(seed: 999UL);

        // Starting coins = 150, manual rotate costs 350 -> rejected atomically without mutating coins!
        (bool rotFail, string rotMsg) = session.RotateMarketNow();
        Assert.False(rotFail);
        Assert.Contains("InsufficientCoins", rotMsg);
        Assert.Equal(150u, session.CurrentFarm.Coins);

        // Buy Plot #4 for 100 coins -> succeeds, 50 coins left, Plot #5 now costs 150 coins (100 * 1.5^1)!
        Assert.True(session.BuyPlot().Success);
        Assert.Equal(4u, session.CurrentFarm.TotalPlots);
        Assert.Equal(50u, session.CurrentFarm.Coins);
        Assert.Equal(150u, session.CurrentFarm.NextPlotPrice);

        // Attempt to buy Plot #5 with only 50 coins -> rejected atomically!
        Assert.False(session.BuyPlot().Success);
        Assert.Equal(4u, session.CurrentFarm.TotalPlots);
        Assert.Equal(50u, session.CurrentFarm.Coins);
    }
}
