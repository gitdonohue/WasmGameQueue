using TermFarm2.Model;
using WasmGameQueue.Protocol;

namespace TermFarm2.Client;

/// <summary>
/// Client-side helpers over the farm view records generated from <c>model/termfarm2.wit</c>
/// (<see cref="FarmView"/>, <see cref="PlotView"/>, ...). All game math and derived values are computed in the guest.
/// </summary>
public static class FarmViewExtensions
{
    // Idle-frame display projections (zero WASM calls between scheduled events per Call-Trace Equivalence).
    extension(PlotView plot)
    {
        public bool IsReadyAt(ulong displayTick) =>
            !plot.IsEmpty && (plot.IsReady || displayTick >= plot.ReadyAt.GetValueOrDefault());

        public ulong RemainingTicksAt(ulong displayTick)
        {
            ulong readyAt = plot.ReadyAt.GetValueOrDefault();
            if (plot.IsEmpty || displayTick >= readyAt) return 0;
            return readyAt - displayTick;
        }

        public double ProgressPercentAt(ulong displayTick)
        {
            if (plot.IsEmpty) return 0.0;
            ulong plantedAt = plot.PlantedAt.GetValueOrDefault();
            ulong growTime = plot.GrowTime.GetValueOrDefault();
            if (growTime == 0 || displayTick >= plot.ReadyAt.GetValueOrDefault()) return 100.0;
            if (displayTick <= plantedAt) return 0.0;
            double ratio = (double)(displayTick - plantedAt) / growTime;
            return Math.Clamp(ratio * 100.0, 0.0, 100.0);
        }
    }

    extension(FarmView farm)
    {
        public ulong MarketRotationRemainingAt(ulong displayTick) =>
            farm.NextMarketRotationTick > displayTick ? farm.NextMarketRotationTick - displayTick : 0;
    }

    extension(FarmView)
    {
        public static FarmView Empty =>
            new(0, 0, 0, 0, 0, 0, 0, 0, 0, 0.0, false, 0, false, 0, 0.0, 0, 0, 0, string.Empty, [], [], [], []);

        public static string FormatDuration(ulong seconds)
        {
            ulong hours = seconds / 3600;
            ulong minutes = (seconds % 3600) / 60;
            ulong secs = seconds % 60;
            if (hours > 0)
            {
                return $"{hours}h {minutes:D2}m {secs:D2}s";
            }
            if (minutes > 0)
            {
                return $"{minutes}m {secs:D2}s";
            }
            return $"{secs}s";
        }
    }
}

public sealed record QueueActivityEntry(
    ulong Sequence,
    ulong Tick,
    string CommandSummary,
    OutcomeStatus Status,
    string DetailMessage,
    int SteppedAutonomousEvents,
    ulong? NextEventTick);

public sealed record ServerValidationReport(
    bool IsValid,
    int CommandsReplayed,
    ulong ElapsedLogicalTicks,
    int ServerAutonomousEventSteps,
    Sha256Digest ClientStateDigest,
    Sha256Digest ServerStateDigest,
    Sha256Digest ClientTranscriptDigest,
    Sha256Digest ServerTranscriptDigest,
    TimeSpan ReplayDuration,
    string Summary);
