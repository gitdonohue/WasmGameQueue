using TermFarm2.Client;
using WasmGameQueue.Protocol;
using Xunit;

namespace TermFarm2.Tests;

public sealed class TermFarm2InProcessGuestTests
{
    private static TermFarm2SessionController CreateSession(bool inProcess) =>
        new(TermFarm2Catalog.LoadDefault(), new TermFarm2SessionOptions(InProcessGuest: inProcess));

    private static void PlayScript(TermFarm2SessionController session)
    {
        session.StartNewSession(seed: 777UL);
        string seed = session.CurrentFarm.MarketListings[0].Id;
        Assert.True(session.BuySeed(seed, 2).Success);
        Assert.True(session.PlantSeed(seed).Success);
        Assert.True(session.PlantSeed(seed).Success);
        session.FastForward(3_600);
        Assert.True(session.Harvest().Success);
        Assert.True(session.SellCrops().Success);
        Assert.True(session.ApplyLiveOpsOverlay("harvest-festival").Success);
        Assert.False(session.RotateMarketNow().Success);
        session.FastForward(14_400);
        session.CreateCheckpointSnapshot();
    }

    [Fact]
    public void InProcessGuest_MatchesSandboxedWasmBitForBit()
    {
        using TermFarm2SessionController wasm = CreateSession(inProcess: false);
        using TermFarm2SessionController inProcess = CreateSession(inProcess: true);
        Assert.True(inProcess.UsesInProcessGuest);

        PlayScript(wasm);
        PlayScript(inProcess);

        Assert.Equal(wasm.CurrentFarm.Coins, inProcess.CurrentFarm.Coins);
        Assert.Equal(wasm.CurrentFarm.Plots, inProcess.CurrentFarm.Plots);
        Assert.Equal(wasm.CurrentFarm.MarketListings, inProcess.CurrentFarm.MarketListings);
        Assert.Equal(wasm.RollingTranscriptDigest, inProcess.RollingTranscriptDigest);
        Assert.Equal(wasm.LastSnapshotDigest, inProcess.LastSnapshotDigest);

        // The authoritative replay always runs the sandboxed artifact.
        ServerValidationReport report = inProcess.ValidateSessionOnAuthoritativeServer();
        Assert.True(report.IsValid, report.Summary);
    }

    [Fact]
    public void InProcessGuest_SessionsDoNotShareGuestStatics()
    {
        using TermFarm2SessionController a = CreateSession(inProcess: true);
        using TermFarm2SessionController b = CreateSession(inProcess: true);
        a.StartNewSession(seed: 1UL);
        b.StartNewSession(seed: 2UL);

        Assert.True(a.BuySeed(a.CurrentFarm.MarketListings[0].Id, 1).Success);
        uint coinsA = a.CurrentFarm.Coins;

        b.FastForward(60);
        a.FastForward(60);
        Assert.Equal(coinsA, a.CurrentFarm.Coins);
        Assert.Equal(150u, b.CurrentFarm.Coins);
        Assert.NotEqual(Sha256Digest.Zero, a.RollingTranscriptDigest);
    }
}
