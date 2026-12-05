using R3;
using TermFarm2.Client;
using Termina.Extensions;
using Termina.Layout;
using Termina.Reactive;
using Termina.Rendering;
using Termina.Terminal;
using WasmGameQueue.Protocol;

namespace TermFarm2.Cli;

/// <summary>
/// Declarative Termina TUI Page rendering the TermFarm2 game over reactive <see cref="TuiSnapshot"/> state.
/// </summary>
public sealed class TermFarm2TuiPage : ReactivePage<TermFarm2TuiViewModel>
{
    public override ILayoutNode BuildLayout()
    {
        return Layouts.Vertical()
            // Top HUD Header + Tab Bar
            .WithChild(
                ViewModel.State
                    .Select<TuiSnapshot, ILayoutNode>(BuildHeaderPanel)
                    .AsLayout(RenderFrameProvider)
                    .Height(5))
            // Notification / Status Banner
            .WithChild(
                ViewModel.State
                    .Select<TuiSnapshot, ILayoutNode>(BuildNoticeBanner)
                    .AsLayout(RenderFrameProvider)
                    .Height(3))
            // Main Active Tab Content
            .WithChild(
                ViewModel.State
                    .Select<TuiSnapshot, ILayoutNode>(BuildMainContent)
                    .AsLayout(RenderFrameProvider)
                    .Fill())
            // Footer Keybind Bar
            .WithChild(BuildFooterBar().Height(2));
    }

    private static LayoutNode BuildHeaderPanel(TuiSnapshot s)
    {
        FarmView farm = s.Farm;
        ulong now = s.DisplayTick;
        int readyNow = farm.Plots.Count(p => p.IsReadyAt(now));
        int growingNow = farm.Plots.Count(p => !p.IsEmpty && !p.IsReadyAt(now));

        string horizon = s.NextEventTick is ulong nextEv
            ? FarmView.FormatDuration(nextEv > now ? nextEv - now : 0)
            : "Quiescent";
        string clockBadge = s.LiveClockRunning ? "▶1x" : "⏸";

        string hudLine =
            $"🪙 {farm.Coins:N0}c  │  Plots: {farm.TotalPlots} (next {farm.NextPlotPrice}c)  │  " +
            $"{readyNow} ready, {growingNow} growing  │  " +
            $"⏱ {FarmView.FormatDuration(now)} [{clockBadge}]  │  Next WASM: {horizon}";

        LayoutNode tabBar = Layouts.Horizontal()
            .WithChild(BuildTabPill("F1 🌱 Farm", s.ActiveTab == TermFarm2Tab.Farm).WidthAuto())
            .WithChild(new TextNode("  ").Width(2))
            .WithChild(BuildTabPill($"F2 🎒 Inventory ({farm.TotalSeeds}s/{farm.TotalCrops}c)", s.ActiveTab == TermFarm2Tab.Inventory).WidthAuto())
            .WithChild(new TextNode("  ").Width(2))
            .WithChild(BuildTabPill("F3 🏪 Market", s.ActiveTab == TermFarm2Tab.Market).WidthAuto())
            .WithChild(new TextNode("  ").Width(2))
            .WithChild(BuildTabPill($"F4 ⚡ Queue ({s.RecordedCommandCount})", s.ActiveTab == TermFarm2Tab.Queue).WidthAuto())
            .WithChild(new EmptyNode().WidthFill())
            .Height(1);

        return new PanelNode()
            .WithTitle("🌾 termfarm2 · WasmGameQueue TUI (C# WASM Component + Termina)")
            .WithBorder(BorderStyle.Rounded)
            .WithBorderColor(Color.Green)
            .WithTitleColor(Color.BrightGreen)
            .WithContent(
                Layouts.Vertical()
                    .WithChild(new TextNode(hudLine).WithForeground(Color.BrightYellow).Bold().NoWrap().Height(1))
                    .WithChild(new TextNode(string.Empty).Height(1))
                    .WithChild(tabBar));
    }

    private static TextNode BuildTabPill(string label, bool active)
    {
        var node = new TextNode(active ? $"[{label}]" : $" {label} ").NoWrap();
        return active
            ? node.WithForeground(Color.Black).WithBackground(Color.BrightGreen).Bold()
            : node.WithForeground(Color.Gray);
    }

    private static LayoutNode BuildNoticeBanner(TuiSnapshot s)
    {
        (Color border, Color fg) = s.Notice.Severity switch
        {
            NoticeSeverity.Success => (Color.Green, Color.BrightGreen),
            NoticeSeverity.Warning => (Color.Yellow, Color.BrightYellow),
            NoticeSeverity.Error => (Color.Red, Color.BrightRed),
            _ => (Color.Cyan, Color.BrightCyan),
        };

        return new PanelNode()
            .WithTitle(s.Notice.Title)
            .WithBorder(BorderStyle.Rounded)
            .WithBorderColor(border)
            .WithTitleColor(fg)
            .WithContent(new TextNode(s.Notice.Message).WithForeground(fg).NoWrap());
    }

    private static LayoutNode BuildMainContent(TuiSnapshot s) => s.ActiveTab switch
    {
        TermFarm2Tab.Farm => BuildFarmTab(s),
        TermFarm2Tab.Inventory => BuildInventoryTab(s),
        TermFarm2Tab.Market => BuildMarketTab(s),
        _ => BuildQueueTab(s),
    };

    private static LayoutNode BuildFarmTab(TuiSnapshot s)
    {
        FarmView farm = s.Farm;
        ulong now = s.DisplayTick;

        string seedSummary = farm.Seeds.Count == 0
            ? "Seed Pouch: empty — press [1/2/3] or switch to Market [F3] to buy seeds."
            : "Selected Seed ([ / ] to cycle, [P] to plant): " + string.Join("   ",
                farm.Seeds.Select(st =>
                    string.Equals(st.Id, s.SelectedSeedId, StringComparison.Ordinal)
                        ? $"▶ {st.Icon} {st.Id} ({st.Amount}x)"
                        : $"{st.Icon} {st.Id} ({st.Amount}x)"));

        var vertical = Layouts.Vertical()
            .WithChild(
                new PanelNode()
                    .WithTitle("Farm Actions")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.Cyan)
                    .WithTitleColor(Color.BrightCyan)
                    .WithContent(new TextNode(seedSummary).WithForeground(Color.White).NoWrap())
                    .Height(3));

        // Build plot cards + trailing expand card in rows of 3
        var cards = new List<LayoutNode>(farm.Plots.Count + 1);
        foreach (PlotView plot in farm.Plots)
        {
            cards.Add(BuildPlotCard(plot, now, s.SelectedSeedId));
        }
        cards.Add(BuildExpandPlotCard(farm));

        const int columnsPerRow = 3;
        for (int rowStart = 0; rowStart < cards.Count; rowStart += columnsPerRow)
        {
            var row = Layouts.Horizontal();
            for (int c = 0; c < columnsPerRow; c++)
            {
                int idx = rowStart + c;
                if (idx < cards.Count)
                {
                    row.WithChild(cards[idx].Fill());
                }
                else
                {
                    row.WithChild(new EmptyNode().Fill());
                }
            }
            vertical.WithChild(row.Height(6));
        }

        vertical.WithChild(new EmptyNode().Fill());
        return vertical;
    }

    private static LayoutNode BuildPlotCard(PlotView plot, ulong now, string? selectedSeedId)
    {
        string title = $"Plot #{plot.Index + 1}";

        if (plot.IsEmpty)
        {
            string hint = selectedSeedId is not null
                ? $"[P] Plant {selectedSeedId}"
                : "Buy seeds [1/2/3]";

            return new PanelNode()
                .WithTitle(title)
                .WithBorder(BorderStyle.Rounded)
                .WithBorderColor(Color.DarkGray)
                .WithTitleColor(Color.Gray)
                .WithContent(
                    Layouts.Vertical()
                        .WithChild(new TextNode("Empty Soil").WithForeground(Color.Gray).NoWrap().Height(1))
                        .WithChild(new TextNode(string.Empty).Height(1))
                        .WithChild(new TextNode(hint).WithForeground(Color.DarkGray).NoWrap().Height(1)));
        }

        bool ready = plot.IsReadyAt(now);
        double pct = plot.ProgressPercentAt(now);

        if (ready)
        {
            return new PanelNode()
                .WithTitle(title)
                .WithBorder(BorderStyle.Rounded)
                .WithBorderColor(Color.BrightGreen)
                .WithTitleColor(Color.BrightGreen)
                .WithContent(
                    Layouts.Vertical()
                        .WithChild(new TextNode($"{plot.Icon} {plot.CropId}").WithForeground(Color.BrightWhite).Bold().NoWrap().Height(1))
                        .WithChild(
                            new ProgressBarNode()
                                .WithColor(Color.BrightGreen)
                                .WithValue(1.0)
                                .WithLabel("{0:P0}")
                                .Height(1))
                        .WithChild(new TextNode("✨ READY — Press [H] to harvest").WithForeground(Color.BrightGreen).NoWrap().Height(1)));
        }

        ulong rem = plot.RemainingTicksAt(now);
        return new PanelNode()
            .WithTitle(title)
            .WithBorder(BorderStyle.Rounded)
            .WithBorderColor(Color.Cyan)
            .WithTitleColor(Color.BrightCyan)
            .WithContent(
                Layouts.Vertical()
                    .WithChild(new TextNode($"{plot.Icon} {plot.CropId}").WithForeground(Color.White).Bold().NoWrap().Height(1))
                    .WithChild(
                        new ProgressBarNode()
                            .WithColor(Color.Cyan)
                            .WithValue(pct / 100.0)
                            .WithLabel("{0:P0}")
                            .Height(1))
                    .WithChild(new TextNode($"⏳ {FarmView.FormatDuration(rem)} remaining").WithForeground(Color.BrightCyan).NoWrap().Height(1)));
    }

    private static LayoutNode BuildExpandPlotCard(FarmView farm)
    {
        Color border = farm.CanBuyPlot ? Color.Yellow : Color.DarkGray;
        Color accent = farm.CanBuyPlot ? Color.BrightYellow : Color.Gray;

        return new PanelNode()
            .WithTitle($"+ Buy Plot #{farm.TotalPlots + 1}")
            .WithBorder(BorderStyle.Rounded)
            .WithBorderColor(border)
            .WithTitleColor(accent)
            .WithContent(
                Layouts.Vertical()
                    .WithChild(new TextNode($"Price: {farm.NextPlotPrice} coins ({farm.PlotPriceGrowth:0.##}x)").WithForeground(accent).Bold().NoWrap().Height(1))
                    .WithChild(new TextNode(farm.CanBuyPlot ? "Affordable now!" : $"Need {farm.NextPlotPrice - farm.Coins} more coins").WithForeground(Color.Gray).NoWrap().Height(1))
                    .WithChild(new TextNode("Press [N] to expand farm").WithForeground(accent).NoWrap().Height(1)));
    }

    private static LayoutNode BuildInventoryTab(TuiSnapshot s)
    {
        FarmView farm = s.Farm;

        string seedsBody = farm.Seeds.Count == 0
            ? "No seeds in pouch.\nSwitch to Market [F3] or press [1/2/3] to buy seeds."
            : string.Join("\n", farm.Seeds.Select(st =>
            {
                string marker = string.Equals(st.Id, s.SelectedSeedId, StringComparison.Ordinal) ? "▶ " : "  ";
                return $"{marker}{st.Icon} {st.Amount,3}x  {st.Id,-14}  ([P] to plant)";
            }));

        string cropsBody = farm.Crops.Count == 0
            ? "No harvested crops in barn.\nHarvest mature crops with [H]."
            : string.Join("\n", farm.Crops.Select(c =>
                $"  {c.Icon} {c.Amount,3}x  {c.Id,-14}  {c.UnitSellPrice}c ea  =  {c.TotalSellValue}c")) +
              $"\n\n  Total Barn Value: {farm.TotalBarnValue:N0} coins  (Press [S] to sell all)";

        return Layouts.Horizontal()
            .WithChild(
                new PanelNode()
                    .WithTitle($"🌱 Seed Pouch ({farm.TotalSeeds} total)")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.Cyan)
                    .WithTitleColor(Color.BrightCyan)
                    .WithPadding(1)
                    .WithContent(new TextNode(seedsBody).WithForeground(Color.White))
                    .Fill())
            .WithChild(
                new PanelNode()
                    .WithTitle($"🧺 Harvested Crops Barn ({farm.TotalCrops} total · {farm.TotalBarnValue:N0}c)")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.Yellow)
                    .WithTitleColor(Color.BrightYellow)
                    .WithPadding(1)
                    .WithContent(new TextNode(cropsBody).WithForeground(Color.White))
                    .Fill());
    }

    private static LayoutNode BuildMarketTab(TuiSnapshot s)
    {
        FarmView farm = s.Farm;
        ulong now = s.DisplayTick;
        ulong rotRem = farm.MarketRotationRemainingAt(now);
        string trendSign = farm.MarketTrendPercent >= 0 ? $"+{farm.MarketTrendPercent}%" : $"{farm.MarketTrendPercent}%";

        string marketSummary =
            $"Rotates in: {FarmView.FormatDuration(rotRem)} (every {FarmView.FormatDuration(farm.MarketRotationTicks)} via step-next-event)  |  " +
            $"Trend: {trendSign}  |  Catalog: {farm.CropCatalogSize} crops  |  " +
            $"[R] Manual Rotate ({farm.ManualRotateCost}c)";

        var cardsRow = Layouts.Horizontal();
        for (int i = 0; i < farm.MarketListings.Count; i++)
        {
            MarketListingView item = farm.MarketListings[i];
            string buyLine = item.IsModified
                ? $"Buy:  {item.BuyPrice}c (base {item.BaseBuyPrice}c)"
                : $"Buy:  {item.BuyPrice}c";
            string profitStr = item.ProfitPerSeed >= 0 ? $"+{item.ProfitPerSeed}c" : $"{item.ProfitPerSeed}c";
            string trendStr = item.TrendPercent >= 0 ? $"+{item.TrendPercent}%" : $"{item.TrendPercent}%";
            bool canBuy1 = farm.Coins >= item.BuyPrice;
            bool canBuy5 = farm.Coins >= item.BuyPrice * 5;

            string body =
                $"{buyLine}\n" +
                $"Sell: {item.SellPrice}c ({profitStr}/seed)\n" +
                $"Grow: {FarmView.FormatDuration(item.GrowTimeTicks)}\n" +
                $"Mod:  {trendStr}\n\n" +
                $"[{i + 1}] Buy 1 ({item.BuyPrice}c){(canBuy1 ? "" : " - low coins")}\n" +
                $"[Shift+{i + 1}] Buy 5 ({item.BuyPrice * 5}c){(canBuy5 ? "" : " - low coins")}";

            cardsRow.WithChild(
                new PanelNode()
                    .WithTitle($"({i + 1}) {item.Icon} {item.Id}")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(canBuy1 ? Color.BrightCyan : Color.DarkGray)
                    .WithTitleColor(Color.BrightWhite)
                    .WithPadding(1)
                    .WithContent(new TextNode(body).WithForeground(Color.White))
                    .Fill());
        }

        return Layouts.Vertical()
            .WithChild(
                new PanelNode()
                    .WithTitle("🏪 Rotating Seed Market")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.Magenta)
                    .WithTitleColor(Color.BrightMagenta)
                    .WithContent(new TextNode(marketSummary).WithForeground(Color.White).NoWrap())
                    .Height(3))
            .WithChild(cardsRow.Height(11))
            .WithChild(new EmptyNode().Fill());
    }

    private static LayoutNode BuildQueueTab(TuiSnapshot s)
    {
        string overlaysSummary = s.Overlays.Count == 0
            ? "None"
            : string.Join(", ", s.Overlays.Select(o => $"{o.Icon} {o.Title} [{(o.IsActive ? "ACTIVE" : "available - press O")}]"));

        string snapText = s.LastSnapshotDigest is Sha256Digest snap
            ? $"{snap.ToHex()[..16]}…"
            : "(none yet - press [C])";

        string validationLine = s.LastValidation is ServerValidationReport r
            ? $"Last Server Replay: {(r.IsValid ? "✅ PASS" : "❌ FAIL")} — {r.Summary}"
            : "Last Server Replay: not run yet — press [V] to run clean-room server replay validation";

        string telemetry =
            $"Queue Length: {s.RecordedCommandCount} commands   |   Elapsed Ticks: {s.DisplayTick:N0}   |   Autonomous Event Jumps: {s.TotalAutonomousEventSteps}\n" +
            $"Logic SHA-256: {s.LogicDigest.ToHex()[..16]}…   |   Transcript SHA-256: {s.RollingTranscriptDigest.ToHex()[..16]}…   |   Snapshot: {snapText}\n" +
            $"Live-Ops Overlays: {overlaysSummary}\n" +
            $"{validationLine}";

        string logLines = s.RecentActivity.Count == 0
            ? "(no queue envelopes recorded yet)"
            : string.Join("\n", s.RecentActivity.Select(e =>
            {
                string stepBadge = e.SteppedAutonomousEvents > 0 ? $" [+{e.SteppedAutonomousEvents} step]" : string.Empty;
                string nextStr = e.NextEventTick is ulong n ? $"next@{n}" : "quiescent";
                return $"#{e.Sequence:D3} @t={e.Tick,6}s {e.CommandSummary,-32} → {e.Status}{stepBadge} ({e.DetailMessage}; {nextStr})";
            }));

        return Layouts.Vertical()
            .WithChild(
                new PanelNode()
                    .WithTitle("⚡ WasmGameQueue Telemetry ([V] Verify · [O] Overlay · [C] Snap · [X] New)")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.Blue)
                    .WithTitleColor(Color.BrightCyan)
                    .WithContent(new TextNode(telemetry).WithForeground(Color.White))
                    .Height(6))
            .WithChild(
                new PanelNode()
                    .WithTitle($"Recent WGQI / WGQO Queue Envelopes (latest {s.RecentActivity.Count} of {s.RecordedCommandCount})")
                    .WithBorder(BorderStyle.Rounded)
                    .WithBorderColor(Color.DarkGray)
                    .WithTitleColor(Color.Gray)
                    .WithContent(new TextNode(logLines).WithForeground(Color.Gray).NoWrap())
                    .Fill());
    }

    private static LayoutNode BuildFooterBar()
    {
        return Layouts.Vertical()
            .WithChild(
                new TextNode("[F1-F4/Tab] Tabs  [1/2/3] Buy (+Shift:x5)  [P] Plant  [H] Harvest  [S] Sell  [N] Plot  [R] Rotate")
                    .WithForeground(Color.BrightBlack)
                    .NoWrap()
                    .Height(1))
            .WithChild(
                new TextNode("[Space] Pause  [M] +1m  [W] +5m  [T] +Rot  [V] Verify  [O] Overlay  [C] Snap  [X] New  [Q] Quit")
                    .WithForeground(Color.BrightBlack)
                    .NoWrap()
                    .Height(1));
    }
}
