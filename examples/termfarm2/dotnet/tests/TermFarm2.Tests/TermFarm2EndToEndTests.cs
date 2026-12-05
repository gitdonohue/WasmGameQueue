using TermFarm2.Client;
using WasmGameQueue.Protocol;
using WasmGameQueue.Runtime.Sequencer;
using Xunit;

namespace TermFarm2.Tests;

public sealed class TermFarm2EndToEndTests
{
    [Fact]
    public void RustCatalog_LoadsAndVerifiesWasmAndStaticDataSha256DigestsBitForBit()
    {
        TermFarm2Catalog catalog = TermFarm2Catalog.LoadDefault();

        Assert.Equal("termfarm2", catalog.GameId);
        Assert.True(catalog.LogicWasmBytes.Length > 0);
        Assert.NotEqual(Sha256Digest.Zero, catalog.LogicDigest);
        Assert.Equal(2, catalog.BootstrapPacks.Count);
        Assert.Contains(catalog.BootstrapPacks, p => p.Namespace == "termfarm.economy" && p.Mode == DataLoadMode.ReplaceAll);
        Assert.Contains(catalog.BootstrapPacks, p => p.Namespace == "termfarm.crops" && p.Mode == DataLoadMode.ReplaceAll);
        Assert.Single(catalog.LiveOpsOverlays);
        Assert.Equal("harvest-festival", catalog.LiveOpsOverlays[0].Id);
        Assert.Equal(DataLoadMode.Overlay, catalog.LiveOpsOverlays[0].Mode);
        Assert.Equal(["termfarm.crops", "termfarm.economy"], catalog.GetNamespaces());
        Assert.Equal(2, catalog.GetStaticDataPacks("termfarm.crops").Count);
        Assert.Single(catalog.GetStaticDataPacks("termfarm.economy"));
    }

    [Fact]
    public void TermFarm2RustComponent_BootstrapsExactTermFarm2Defaults_AndSkipsIdleTicks()
    {
        using TermFarm2SessionController session = TermFarm2SessionController.CreateDefault();
        session.StartNewSession(seed: 12345UL);

        string logDump = string.Join(" | ", session.ActivityLog.Select(a => $"{a.CommandSummary}=>{a.Status}({a.DetailMessage})"));
        Assert.True(session.ComponentInfo is not null, logDump);
        Assert.Equal("termfarm2", session.ComponentInfo!.GameId);
        Assert.Equal(150u, session.CurrentFarm.Coins);
        Assert.Equal(3u, session.CurrentFarm.TotalPlots);
        Assert.Equal(13u, session.CurrentFarm.CropCatalogSize);
        Assert.Equal(3, session.CurrentFarm.MarketListings.Count);
        Assert.Equal(100u, session.CurrentFarm.NextPlotPrice);
        Assert.Equal(1.5, session.CurrentFarm.PlotPriceGrowth);
        Assert.True(session.CurrentFarm.CanBuyPlot);
        Assert.Equal(350u, session.CurrentFarm.ManualRotateCost);
        Assert.False(session.CurrentFarm.CanRotateMarket);
        Assert.Equal(14_400UL, session.CurrentFarm.MarketRotationTicks);

        // Derived listing metrics are computed in Rust
        foreach (MarketListingView listing in session.CurrentFarm.MarketListings)
        {
            Assert.Equal((int)listing.SellPrice - (int)listing.BuyPrice, listing.ProfitPerSeed);
        }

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
        using TermFarm2SessionController session = TermFarm2SessionController.CreateDefault();
        session.StartNewSession(seed: 20261129UL);

        MarketListingView chosenSeed = session.CurrentFarm.MarketListings[0];
        uint initialCoins = session.CurrentFarm.Coins;

        // 1. Buy 2 seeds from the market
        (bool buyOk, string buyMsg) = session.BuySeed(chosenSeed.Id, 2);
        Assert.True(buyOk);
        Assert.Contains(chosenSeed.Id, buyMsg);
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
        Assert.All(notes, n => Assert.Contains("ready to harvest", n));
        Assert.Equal(2u, session.CurrentFarm.ReadyToHarvest);

        // 4. Harvest mature plots & verify Rust-computed barn value before selling
        (bool harvestOk, string harvestMsg) = session.Harvest();
        Assert.True(harvestOk);
        Assert.Contains("Harvested", harvestMsg);
        Assert.Equal(2u, session.CurrentFarm.TotalCrops);
        Assert.True(session.CurrentFarm.TotalBarnValue > 0);
        Assert.Equal(session.CurrentFarm.Crops[0].TotalSellValue, session.CurrentFarm.TotalBarnValue);

        (bool sellOk, string sellMsg) = session.SellCrops();
        Assert.True(sellOk);
        Assert.Contains("Sold 2 crop(s)", sellMsg);
        Assert.Equal(0u, session.CurrentFarm.TotalCrops);
        Assert.Equal(0u, session.CurrentFarm.TotalBarnValue);
        Assert.True(session.CurrentFarm.Coins > initialCoins - chosenSeed.BuyPrice * 2);

        // 5. Fast-forward one full market rotation -> autonomous market rotation fires in 1 event step!
        (ResponseEnvelope rotResp, _) = session.FastForward(session.CurrentFarm.MarketRotationTicks);
        Assert.True(rotResp.ScheduledSteps.Count >= 1);
        Assert.Contains(
            rotResp.ScheduledSteps.SelectMany(s => s.Events),
            ev => ev.EventKind == "market.rotated");

        // 6. Apply Rust-authored Live-Ops Harvest Festival static data overlay mid-session (adds 🎃 pumpkin -> 14 crops!)
        Assert.Equal(["termfarm.crops", "termfarm.economy"], session.GetActiveStaticDataNamespaces());
        Assert.Single(session.GetActiveStaticDataPacks("termfarm.crops"));

        string overlayId = session.Catalog.LiveOpsOverlays[0].Id;
        Assert.True(session.ApplyLiveOpsOverlay(overlayId).Success);
        Assert.True(session.IsOverlayActive(overlayId));
        Assert.Equal(14u, session.CurrentFarm.CropCatalogSize);
        Assert.Equal(2, session.GetActiveStaticDataPacks("termfarm.crops").Count);
        Assert.True(session.TryGetLatestStaticData("termfarm.crops", out StaticDataPack? latestCropsPack));
        Assert.Equal(DataLoadMode.Overlay, latestCropsPack!.Mode);

        // 7. Create WGQS Snapshot & run Authoritative Server Replay Validation!
        Sha256Digest snapDigest = session.CreateCheckpointSnapshot();
        Assert.NotEqual(Sha256Digest.Zero, snapDigest);

        ServerValidationReport validation = session.ValidateSessionOnAuthoritativeServer();
        Assert.True(validation.IsValid, validation.Summary);
        Assert.Equal(session.RollingTranscriptDigest, validation.ServerTranscriptDigest);
        Assert.Equal(validation.ClientStateDigest, validation.ServerStateDigest);

        // 8. Export & reload portable WGQI replay archive into a brand-new controller
        byte[] archive = session.ExportPortableReplayArchive();
        using TermFarm2SessionController reloaded = TermFarm2SessionController.CreateDefault();
        reloaded.LoadPortableReplayArchive(archive);
        Assert.Equal(session.CurrentFarm.Coins, reloaded.CurrentFarm.Coins);
        Assert.Equal(14u, reloaded.CurrentFarm.CropCatalogSize);
        Assert.True(reloaded.IsOverlayActive(overlayId));
    }

    [Fact]
    public void PlotPricing_ManualMarketRotate_AndRuleRejections_MatchTermFarm2Semantics()
    {
        using TermFarm2SessionController session = TermFarm2SessionController.CreateDefault();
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
        Assert.False(session.CurrentFarm.CanBuyPlot);

        // Attempt to buy Plot #5 with only 50 coins -> rejected atomically!
        Assert.False(session.BuyPlot().Success);
        Assert.Equal(4u, session.CurrentFarm.TotalPlots);
        Assert.Equal(50u, session.CurrentFarm.Coins);
    }

    [Fact]
    public void LoadPortableReplayArchive_ThrowsWhenArchiveReferencesMissingLogicArtifact()
    {
        // Build an archive whose LoadLogic references a non-existent digest (simulating corrupted/incompatible save)
        var brokenCommands = new CommandEnvelope[]
        {
            new(0, 0, new InitSessionCommand("broken-save", 1UL, ExecutionProfile.Default, StructuredValue.Empty)),
            new(1, 0, new LoadLogicCommand(Sha256Digest.Compute("non-existent-wasm"u8))),
        };
        byte[] brokenArchive = WireCodec.EncodeCommandQueue(brokenCommands, bundledArtifacts: null);

        using TermFarm2SessionController session = TermFarm2SessionController.CreateDefault();
        Assert.Throws<InvalidOperationException>(() => session.LoadPortableReplayArchive(brokenArchive));
        Assert.Equal(SequencerState.Unbound, session.SequencerState);

        // Session controller remains cleanly usable after rejecting the broken archive
        session.StartNewSession(seed: 42UL);
        Assert.Equal(SequencerState.Active, session.SequencerState);
        Assert.Equal(150u, session.CurrentFarm.Coins);
        Assert.Equal(3u, session.CurrentFarm.TotalPlots);
    }
}
