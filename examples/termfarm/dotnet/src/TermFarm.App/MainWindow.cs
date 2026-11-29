using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Text;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TermFarm.Client;
using Windows.Graphics;
using Windows.System;
using Windows.UI;

namespace TermFarm.App;

/// <summary>
/// Windows App SDK (WinUI 3) desktop front-end for TermFarm powered by WasmGameQueue
/// and the compiled Rust <c>termfarm_logic.wasm</c> WebAssembly Component.
/// </summary>
public sealed class MainWindow : Window
{
    private readonly TermFarmSessionController _session;
    private readonly Microsoft.UI.Dispatching.DispatcherQueueTimer _liveTimer;
    private readonly string _saveFilePath;

    private bool _liveClockRunning = true;
    private int _selectedTabIndex;
    private string? _selectedSeedId;

    // Header HUD controls
    private readonly TextBlock _coinsValueText = new();
    private readonly TextBlock _plotsValueText = new();
    private readonly TextBlock _cropsStatusText = new();
    private readonly TextBlock _clockValueText = new();
    private readonly TextBlock _nextHorizonValueText = new();
    private readonly Button _pauseResumeButton = new();
    private readonly InfoBar _notificationBar = new();

    // Tab navigation buttons & content container
    private readonly Button[] _tabButtons = new Button[4];
    private readonly ScrollViewer _tabContentScroller = new();

    // Live in-place bindings for the active tab (avoid recreating controls on 1 Hz ticks)
    private sealed record GrowingPlotBinding(PlotView Plot, ProgressBar Progress, TextBlock RemainingText);
    private readonly List<GrowingPlotBinding> _growingPlotBindings = [];
    private readonly List<Button> _plantHereButtons = [];
    private ComboBox? _seedCombo;
    private bool _pendingRebuildAfterDropDownClose;
    private TextBlock? _marketCountdownText;
    private TextBlock? _queueTelemetryText;
    private int _lastRenderedReadyCount = -1;

    public MainWindow()
    {
        Title = "TermFarm — WasmGameQueue (.NET 10 + Windows App SDK + Rust WASM Component)";
        TryApplyBackdrop();
        TryResizeWindow(1240, 840);

        _saveFilePath = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "WasmGameQueue",
            "TermFarm",
            "termfarm-session.wgqi");

        _session = TermFarmSessionController.CreateDefault();

        if (File.Exists(_saveFilePath))
        {
            try
            {
                _session.LoadPortableReplayArchive(File.ReadAllBytes(_saveFilePath));
                ShowNotification("Session Restored", $"Replayed saved command queue ({_session.RecordedCommands.Count} commands).", InfoBarSeverity.Success);
            }
            catch (Exception ex)
            {
                _session.StartNewSession(seed: 20261129UL);
                SaveArchiveQuietly();
                ShowNotification(
                    "Started Fresh Farm Session",
                    $"Could not replay prior save ({ex.Message}); initialized fresh session with {_session.CurrentFarm.Coins} coins and {_session.CurrentFarm.TotalPlots} plots.",
                    InfoBarSeverity.Warning);
            }
        }
        else
        {
            _session.StartNewSession(seed: 20261129UL);
            ShowNotification(
                "Welcome to TermFarm on WasmGameQueue!",
                "Buy seeds in the Market, plant them on your Farm plots, fast-forward or idle while crops grow, and validate your offline queue on the Server tab.",
                InfoBarSeverity.Informational);
        }

        Content = BuildRootLayout();

        _liveTimer = DispatcherQueue.CreateTimer();
        _liveTimer.Interval = TimeSpan.FromSeconds(1);
        _liveTimer.Tick += OnLiveTimerTick;
        _liveTimer.Start();

        Closed += OnWindowClosed;

        RefreshAll();
    }

    private UIElement BuildRootLayout()
    {
        var root = new Grid
        {
            Background = BrushFromHex(0x11, 0x16, 0x13),
            Padding = new Thickness(20),
            RowSpacing = 14,
        };
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });

        // Global keyboard shortcuts matching indium114/termfarm
        root.KeyDown += OnRootKeyDown;

        FrameworkElement header = BuildHudHeader();
        Grid.SetRow(header, 0);
        root.Children.Add(header);

        _notificationBar.IsClosable = true;
        Grid.SetRow(_notificationBar, 1);
        root.Children.Add(_notificationBar);

        FrameworkElement navBar = BuildTabBar();
        Grid.SetRow(navBar, 2);
        root.Children.Add(navBar);

        _tabContentScroller.VerticalScrollBarVisibility = ScrollBarVisibility.Auto;
        Grid.SetRow(_tabContentScroller, 3);
        root.Children.Add(_tabContentScroller);

        return root;
    }

    private FrameworkElement BuildHudHeader()
    {
        var card = CreateCardBorder(BrushFromHex(0x19, 0x22, 0x1D), BrushFromHex(0x2D, 0x47, 0x36));
        var outerStack = new StackPanel { Spacing = 12 };

        var topRow = new Grid { ColumnSpacing = 16 };
        topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        var titleStack = new StackPanel { Spacing = 2 };
        titleStack.Children.Add(new TextBlock
        {
            Text = "🌾 termfarm · WasmGameQueue Edition",
            FontSize = 22,
            FontWeight = FontWeights.Bold,
            Foreground = BrushFromHex(0xEC, 0xF5, 0xEE),
        });
        titleStack.Children.Add(new TextBlock
        {
            Text = "Rust WASM Component Logic  •  In-Band Static Data  •  Next-Event Sparse Fast-Forward  •  WinUI 3",
            FontSize = 12,
            Foreground = BrushFromHex(0x8F, 0xA8, 0x97),
        });
        Grid.SetColumn(titleStack, 0);
        topRow.Children.Add(titleStack);

        var timeWarpPanel = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 8,
            VerticalAlignment = VerticalAlignment.Center,
        };

        _pauseResumeButton.Content = "⏸ Pause 1x";
        _pauseResumeButton.Click += (_, _) =>
        {
            _liveClockRunning = !_liveClockRunning;
            _pauseResumeButton.Content = _liveClockRunning ? "⏸ Pause 1x" : "▶ Resume 1x";
        };
        timeWarpPanel.Children.Add(_pauseResumeButton);
        timeWarpPanel.Children.Add(CreateWarpButton("+1m", () => 60));
        timeWarpPanel.Children.Add(CreateWarpButton("+5m", () => 300));
        timeWarpPanel.Children.Add(CreateWarpButton("+20m", () => 1200));
        timeWarpPanel.Children.Add(CreateWarpButton(
            "+Rotation",
            () => Math.Max(1UL, _session.CurrentFarm.MarketRotationTicks)));

        Grid.SetColumn(timeWarpPanel, 1);
        topRow.Children.Add(timeWarpPanel);
        outerStack.Children.Add(topRow);

        var statsGrid = new Grid { ColumnSpacing = 12 };
        for (int i = 0; i < 5; i++)
        {
            statsGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }

        AddStatPill(statsGrid, 0, "COINS", _coinsValueText, BrushFromHex(0xF3, 0xC6, 0x4F));
        AddStatPill(statsGrid, 1, "PLOTS", _plotsValueText, BrushFromHex(0x6E, 0xD4, 0x8E));
        AddStatPill(statsGrid, 2, "FARM STATUS", _cropsStatusText, BrushFromHex(0x76, 0xC7, 0xF0));
        AddStatPill(statsGrid, 3, "LOGICAL CLOCK", _clockValueText, BrushFromHex(0xD5, 0xDE, 0xD8));
        AddStatPill(statsGrid, 4, "NEXT WASM EVENT", _nextHorizonValueText, BrushFromHex(0xC7, 0x9B, 0xF2));

        outerStack.Children.Add(statsGrid);
        card.Child = outerStack;
        return card;
    }

    private Button CreateWarpButton(string label, Func<ulong> getSeconds)
    {
        var btn = new Button { Content = $"⏩ {label}" };
        btn.Click += (_, _) =>
        {
            ulong seconds = getSeconds();
            (var receipt, IReadOnlyList<string> notes) = _session.FastForward(seconds);
            string msg = notes.Count > 0
                ? $"{string.Join("  •  ", notes)} ({receipt.ScheduledSteps.Count} WASM event step(s) for {seconds:N0} ticks)"
                : $"Skipped {seconds:N0} idle ticks in {receipt.ScheduledSteps.Count} WASM step(s).";
            ShowNotification($"Fast-Forwarded +{FarmView.FormatDuration(seconds)}", msg, InfoBarSeverity.Informational);
            RefreshAll();
        };
        return btn;
    }

    private FrameworkElement BuildTabBar()
    {
        var bar = new StackPanel
        {
            Orientation = Orientation.Horizontal,
            Spacing = 10,
        };

        string[] labels =
        [
            "🌱  Farm Plots",
            "🎒  Inventory & Barn",
            "🏪  Rotating Market",
            "⚡  Queue & Server Validation",
        ];

        for (int i = 0; i < labels.Length; i++)
        {
            int tabIdx = i;
            var btn = new Button
            {
                Content = labels[i],
                Padding = new Thickness(18, 10, 18, 10),
                FontWeight = FontWeights.SemiBold,
            };
            btn.Click += (_, _) =>
            {
                _selectedTabIndex = tabIdx;
                RefreshTabButtons();
                RebuildActiveTabContent();
            };
            _tabButtons[i] = btn;
            bar.Children.Add(btn);
        }

        RefreshTabButtons();
        return bar;
    }

    private void RefreshAll()
    {
        _pendingRebuildAfterDropDownClose = false;
        FarmView farm = _session.CurrentFarm;
        UpdateHudHeader();

        if (_selectedSeedId is null || !farm.Seeds.Any(s => s.Id == _selectedSeedId))
        {
            _selectedSeedId = farm.Seeds.FirstOrDefault()?.Id;
        }

        RefreshTabButtons();
        RebuildActiveTabContent();
    }

    private void UpdateHudHeader()
    {
        FarmView farm = _session.CurrentFarm;
        ulong now = _session.DisplayTick;

        int readyNow = farm.Plots.Count(p => p.IsReadyAt(now));
        int growingNow = farm.Plots.Count(p => !p.IsEmpty && !p.IsReadyAt(now));

        _coinsValueText.Text = $"🪙 {farm.Coins:N0}";
        _plotsValueText.Text = $"{farm.TotalPlots} plots (next: {farm.NextPlotPrice}c)";
        _cropsStatusText.Text = $"{readyNow} ready  •  {growingNow} growing";
        _clockValueText.Text = $"{FarmView.FormatDuration(now)} (t={now:N0})";

        if (_session.NextEventTick is ulong nextEv)
        {
            ulong rem = nextEv > now ? nextEv - now : 0;
            _nextHorizonValueText.Text = $"in {FarmView.FormatDuration(rem)} (@ t={nextEv:N0})";
        }
        else
        {
            _nextHorizonValueText.Text = "Quiescent (0 WASM calls)";
        }
    }

    private void RefreshLiveClockInPlace()
    {
        FarmView farm = _session.CurrentFarm;
        ulong now = _session.DisplayTick;

        UpdateHudHeader();

        foreach (GrowingPlotBinding binding in _growingPlotBindings)
        {
            double pct = binding.Plot.ProgressPercentAt(now);
            ulong rem = binding.Plot.RemainingTicksAt(now);
            binding.Progress.Value = pct;
            binding.RemainingText.Text = $"⏳ {FarmView.FormatDuration(rem)} remaining ({pct:F0}%)";
        }

        if (_marketCountdownText is not null)
        {
            ulong rotRem = farm.MarketRotationRemainingAt(now);
            _marketCountdownText.Text = $"🏪 Rotating Seed Market  •  Rotates in {FarmView.FormatDuration(rotRem)}";
        }

        if (_queueTelemetryText is not null)
        {
            _queueTelemetryText.Text = FormatQueueTelemetry();
        }
    }

    private string FormatQueueTelemetry() =>
        $"Queue Length: {_session.RecordedCommands.Count} commands   •   " +
        $"Elapsed Ticks: {_session.DisplayTick:N0}   •   " +
        $"WASM Autonomous Event Jumps: {_session.TotalAutonomousEventSteps}   •   " +
        $"Logic SHA-256: {_session.LogicDigest.ToHex()[..16]}…   •   " +
        $"Transcript SHA-256: {_session.RollingTranscriptDigest.ToHex()[..16]}…";

    private void RefreshTabButtons()
    {
        for (int i = 0; i < _tabButtons.Length; i++)
        {
            bool active = i == _selectedTabIndex;
            _tabButtons[i].Background = active
                ? BrushFromHex(0x2B, 0x6A, 0x43)
                : BrushFromHex(0x1C, 0x25, 0x20);
            _tabButtons[i].BorderBrush = active
                ? BrushFromHex(0x57, 0xB8, 0x7B)
                : BrushFromHex(0x2F, 0x3E, 0x35);
        }
    }

    private void RebuildActiveTabContent()
    {
        _growingPlotBindings.Clear();
        _plantHereButtons.Clear();
        _seedCombo = null;
        _marketCountdownText = null;
        _queueTelemetryText = null;
        _lastRenderedReadyCount = _session.CurrentFarm.Plots.Count(p => p.IsReadyAt(_session.DisplayTick));

        _tabContentScroller.Content = _selectedTabIndex switch
        {
            0 => BuildFarmTab(),
            1 => BuildInventoryTab(),
            2 => BuildMarketTab(),
            _ => BuildQueueValidationTab(),
        };
    }

    private UIElement BuildFarmTab()
    {
        FarmView farm = _session.CurrentFarm;
        ulong now = _session.DisplayTick;

        var container = new StackPanel { Spacing = 16 };

        // Top Farm Action Bar
        Border actionCard = CreateCardBorder(BrushFromHex(0x18, 0x20, 0x1B), BrushFromHex(0x2B, 0x3A, 0x31));
        var actionRow = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12 };

        var seedCombo = new ComboBox
        {
            PlaceholderText = farm.Seeds.Count == 0 ? "No seeds owned (visit Market)" : "Select seed to plant",
            MinWidth = 220,
            IsEnabled = farm.Seeds.Count > 0,
        };
        foreach (SeedStackView s in farm.Seeds)
        {
            var item = new ComboBoxItem
            {
                Content = $"{s.Icon} {s.Id} ({s.Amount}x)",
                Tag = s.Id,
            };
            seedCombo.Items.Add(item);
            if (s.Id == _selectedSeedId)
            {
                seedCombo.SelectedItem = item;
            }
        }
        seedCombo.SelectionChanged += (_, _) =>
        {
            if (seedCombo.SelectedItem is ComboBoxItem cbi && cbi.Tag is string id)
            {
                _selectedSeedId = id;
                foreach (Button plantHereBtn in _plantHereButtons)
                {
                    plantHereBtn.Content = $"Plant {id} here";
                }
            }
        };
        seedCombo.DropDownClosed += (_, _) =>
        {
            if (_pendingRebuildAfterDropDownClose)
            {
                _pendingRebuildAfterDropDownClose = false;
                RefreshAll();
            }
        };
        _seedCombo = seedCombo;
        actionRow.Children.Add(seedCombo);

        var plantFirstBtn = new Button
        {
            Content = "🌱 Plant Next Open Plot (P)",
            IsEnabled = _selectedSeedId is not null && farm.Plots.Any(p => p.IsEmpty),
        };
        plantFirstBtn.Click += (_, _) =>
        {
            if (_selectedSeedId is not null)
            {
                ExecuteUserAction(_session.PlantSeed(_selectedSeedId));
            }
        };
        actionRow.Children.Add(plantFirstBtn);

        bool anyReady = farm.Plots.Any(p => p.IsReadyAt(now));
        var harvestAllBtn = new Button
        {
            Content = "🌾 Harvest All Mature Crops (H)",
            Background = anyReady ? BrushFromHex(0x2B, 0x6A, 0x43) : null,
            IsEnabled = anyReady,
        };
        harvestAllBtn.Click += (_, _) => ExecuteUserAction(_session.Harvest());
        actionRow.Children.Add(harvestAllBtn);

        var buyPlotBtn = new Button
        {
            Content = $"➕ Buy Plot #{farm.TotalPlots + 1} ({farm.NextPlotPrice} coins) (N)",
        };
        buyPlotBtn.Click += (_, _) => ExecuteUserAction(_session.BuyPlot());
        actionRow.Children.Add(buyPlotBtn);

        actionCard.Child = actionRow;
        container.Children.Add(actionCard);

        // Plot Grid matching termfarm's dynamic grid layout + trailing "+ Buy Plot" card
        int totalCells = farm.Plots.Count + 1;
        int cols = Math.Max(2, (int)Math.Ceiling(Math.Sqrt(totalCells)));
        int rows = (int)Math.Ceiling((double)totalCells / cols);

        var grid = new Grid { RowSpacing = 14, ColumnSpacing = 14 };
        for (int c = 0; c < cols; c++)
        {
            grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }
        for (int r = 0; r < rows; r++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        }

        for (int i = 0; i < farm.Plots.Count; i++)
        {
            PlotView plot = farm.Plots[i];
            FrameworkElement plotCard = BuildPlotCard(plot, now);
            Grid.SetRow(plotCard, i / cols);
            Grid.SetColumn(plotCard, i % cols);
            grid.Children.Add(plotCard);
        }

        FrameworkElement expandCard = BuildExpandPlotCard(farm);
        Grid.SetRow(expandCard, farm.Plots.Count / cols);
        Grid.SetColumn(expandCard, farm.Plots.Count % cols);
        grid.Children.Add(expandCard);

        container.Children.Add(grid);
        return container;
    }

    private FrameworkElement BuildPlotCard(PlotView plot, ulong now)
    {
        bool ready = plot.IsReadyAt(now);
        SolidColorBrush borderBrush = plot.IsEmpty
            ? BrushFromHex(0x2E, 0x38, 0x32)
            : ready
                ? BrushFromHex(0x4E, 0xC9, 0x78)
                : BrushFromHex(0x3B, 0x5E, 0x7A);

        SolidColorBrush bgBrush = plot.IsEmpty
            ? BrushFromHex(0x16, 0x1D, 0x19)
            : ready
                ? BrushFromHex(0x18, 0x2B, 0x20)
                : BrushFromHex(0x17, 0x22, 0x2A);

        Border card = CreateCardBorder(bgBrush, borderBrush);
        card.MinHeight = 165;

        var stack = new StackPanel { Spacing = 10 };
        stack.Children.Add(new TextBlock
        {
            Text = $"PLOT #{plot.Index + 1}",
            FontSize = 11,
            FontWeight = FontWeights.SemiBold,
            Foreground = BrushFromHex(0x82, 0x99, 0x8A),
        });

        if (plot.IsEmpty)
        {
            stack.Children.Add(new TextBlock
            {
                Text = "🟫  Empty Soil",
                FontSize = 18,
                FontWeight = FontWeights.SemiBold,
                Foreground = BrushFromHex(0x9A, 0xAD, 0xA0),
            });

            if (_selectedSeedId is string seedId)
            {
                var plantHereBtn = new Button { Content = $"Plant {seedId} here" };
                uint idx = plot.Index;
                plantHereBtn.Click += (_, _) =>
                {
                    if (_selectedSeedId is string currentSeed)
                    {
                        ExecuteUserAction(_session.PlantSeed(currentSeed, idx));
                    }
                };
                _plantHereButtons.Add(plantHereBtn);
                stack.Children.Add(plantHereBtn);
            }
            else
            {
                stack.Children.Add(new TextBlock
                {
                    Text = "Buy seeds from the Market tab to plant.",
                    FontSize = 12,
                    Foreground = BrushFromHex(0x6C, 0x7F, 0x73),
                });
            }
        }
        else
        {
            stack.Children.Add(new TextBlock
            {
                Text = $"{plot.Icon}  {plot.CropId}",
                FontSize = 22,
                FontWeight = FontWeights.Bold,
                Foreground = BrushFromHex(0xF0, 0xF7, 0xF2),
            });

            var progress = new ProgressBar
            {
                Minimum = 0,
                Maximum = 100,
                Value = plot.ProgressPercentAt(now),
                Height = 8,
            };
            stack.Children.Add(progress);

            if (ready)
            {
                var harvestPlotBtn = new Button
                {
                    Content = "✨ Ready — Harvest Plot",
                    Background = BrushFromHex(0x2B, 0x6A, 0x43),
                };
                uint idx = plot.Index;
                harvestPlotBtn.Click += (_, _) => ExecuteUserAction(_session.Harvest(idx));
                stack.Children.Add(harvestPlotBtn);
            }
            else
            {
                ulong rem = plot.RemainingTicksAt(now);
                var remainingText = new TextBlock
                {
                    Text = $"⏳ {FarmView.FormatDuration(rem)} remaining ({plot.ProgressPercentAt(now):F0}%)",
                    FontSize = 13,
                    Foreground = BrushFromHex(0x9C, 0xC6, 0xE8),
                };
                _growingPlotBindings.Add(new GrowingPlotBinding(plot, progress, remainingText));
                stack.Children.Add(remainingText);
            }
        }

        card.Child = stack;
        return card;
    }

    private FrameworkElement BuildExpandPlotCard(FarmView farm)
    {
        Border card = CreateCardBorder(BrushFromHex(0x16, 0x21, 0x1A), BrushFromHex(0x36, 0x62, 0x44));
        card.MinHeight = 165;

        var stack = new StackPanel
        {
            Spacing = 10,
            VerticalAlignment = VerticalAlignment.Center,
        };
        stack.Children.Add(new TextBlock
        {
            Text = "➕ Expand Your Farm",
            FontSize = 18,
            FontWeight = FontWeights.Bold,
            Foreground = BrushFromHex(0x8D, 0xE0, 0xA6),
        });
        stack.Children.Add(new TextBlock
        {
            Text = $"Purchase Plot #{farm.TotalPlots + 1} for {farm.NextPlotPrice} coins ({farm.PlotPriceGrowth:0.##}x scaling).",
            TextWrapping = TextWrapping.Wrap,
            FontSize = 13,
            Foreground = BrushFromHex(0xA6, 0xBD, 0xAD),
        });

        var buyBtn = new Button
        {
            Content = $"Buy Plot ({farm.NextPlotPrice} coins)",
            IsEnabled = farm.CanBuyPlot,
        };
        buyBtn.Click += (_, _) => ExecuteUserAction(_session.BuyPlot());
        stack.Children.Add(buyBtn);

        card.Child = stack;
        return card;
    }

    private UIElement BuildInventoryTab()
    {
        FarmView farm = _session.CurrentFarm;
        var container = new StackPanel { Spacing = 18 };

        // Seeds Section
        Border seedsCard = CreateCardBorder(BrushFromHex(0x17, 0x20, 0x24), BrushFromHex(0x2E, 0x4E, 0x5E));
        var seedsStack = new StackPanel { Spacing = 12 };
        seedsStack.Children.Add(new TextBlock
        {
            Text = $"🌱 Seed Pouch ({farm.TotalSeeds} total)",
            FontSize = 18,
            FontWeight = FontWeights.Bold,
        });

        if (farm.Seeds.Count == 0)
        {
            seedsStack.Children.Add(new TextBlock
            {
                Text = "No seeds in pouch. Visit the Rotating Market tab to purchase seeds.",
                Foreground = BrushFromHex(0x8B, 0x9E, 0x95),
            });
        }
        else
        {
            var seedsWrap = new StackPanel { Spacing = 8 };
            foreach (SeedStackView s in farm.Seeds)
            {
                Border itemRow = CreateCardBorder(BrushFromHex(0x1E, 0x2A, 0x30), BrushFromHex(0x32, 0x4A, 0x56));
                var rowGrid = new Grid();
                rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

                var label = new TextBlock
                {
                    Text = $"{s.Icon}  {s.Amount}x {s.Id} seeds",
                    FontSize = 16,
                    FontWeight = FontWeights.SemiBold,
                    VerticalAlignment = VerticalAlignment.Center,
                };
                Grid.SetColumn(label, 0);
                rowGrid.Children.Add(label);

                var plantBtn = new Button
                {
                    Content = "Plant 1 on Farm",
                    IsEnabled = farm.Plots.Any(p => p.IsEmpty),
                };
                string sid = s.Id;
                plantBtn.Click += (_, _) =>
                {
                    _selectedSeedId = sid;
                    ExecuteUserAction(_session.PlantSeed(sid));
                };
                Grid.SetColumn(plantBtn, 1);
                rowGrid.Children.Add(plantBtn);

                itemRow.Child = rowGrid;
                seedsWrap.Children.Add(itemRow);
            }
            seedsStack.Children.Add(seedsWrap);
        }
        seedsCard.Child = seedsStack;
        container.Children.Add(seedsCard);

        // Harvested Crops Barn Section
        Border cropsCard = CreateCardBorder(BrushFromHex(0x1E, 0x20, 0x17), BrushFromHex(0x59, 0x53, 0x2D));
        var cropsStack = new StackPanel { Spacing = 12 };

        var cropsHeader = new Grid();
        cropsHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        cropsHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        uint totalBarnValue = farm.TotalBarnValue;
        cropsHeader.Children.Add(new TextBlock
        {
            Text = $"🧺 Harvested Crops Barn ({farm.TotalCrops} total  •  Market Value: {totalBarnValue} coins)",
            FontSize = 18,
            FontWeight = FontWeights.Bold,
            VerticalAlignment = VerticalAlignment.Center,
        });

        var sellAllBtn = new Button
        {
            Content = $"💰 Sell All Crops (+{totalBarnValue} coins) (S)",
            Background = farm.Crops.Count > 0 ? BrushFromHex(0x6E, 0x58, 0x1F) : null,
            IsEnabled = farm.Crops.Count > 0,
        };
        sellAllBtn.Click += (_, _) => ExecuteUserAction(_session.SellCrops());
        Grid.SetColumn(sellAllBtn, 1);
        cropsHeader.Children.Add(sellAllBtn);
        cropsStack.Children.Add(cropsHeader);

        if (farm.Crops.Count == 0)
        {
            cropsStack.Children.Add(new TextBlock
            {
                Text = "No harvested crops yet. Harvest mature plots on the Farm tab!",
                Foreground = BrushFromHex(0x9A, 0x9D, 0x89),
            });
        }
        else
        {
            var cropsList = new StackPanel { Spacing = 8 };
            foreach (CropStackView c in farm.Crops)
            {
                Border row = CreateCardBorder(BrushFromHex(0x26, 0x28, 0x1D), BrushFromHex(0x47, 0x4A, 0x32));
                var rowGrid = new Grid { ColumnSpacing = 10 };
                rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
                rowGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

                rowGrid.Children.Add(new TextBlock
                {
                    Text = $"{c.Icon}  {c.Amount}x {c.Id}  ({c.UnitSellPrice} coins each)",
                    FontSize = 16,
                    FontWeight = FontWeights.SemiBold,
                    VerticalAlignment = VerticalAlignment.Center,
                });

                string cid = c.Id;
                var sellOneBtn = new Button { Content = $"Sell 1 (+{c.UnitSellPrice}c)" };
                sellOneBtn.Click += (_, _) => ExecuteUserAction(_session.SellCrops(cid, 1));
                Grid.SetColumn(sellOneBtn, 1);
                rowGrid.Children.Add(sellOneBtn);

                var sellStackBtn = new Button { Content = $"Sell All {c.Amount}x (+{c.TotalSellValue}c)" };
                sellStackBtn.Click += (_, _) => ExecuteUserAction(_session.SellCrops(cid, 0));
                Grid.SetColumn(sellStackBtn, 2);
                rowGrid.Children.Add(sellStackBtn);

                row.Child = rowGrid;
                cropsList.Children.Add(row);
            }
            cropsStack.Children.Add(cropsList);
        }

        cropsCard.Child = cropsStack;
        container.Children.Add(cropsCard);
        return container;
    }

    private UIElement BuildMarketTab()
    {
        FarmView farm = _session.CurrentFarm;
        ulong now = _session.DisplayTick;
        var container = new StackPanel { Spacing = 16 };

        // Market rotation banner
        Border headerCard = CreateCardBorder(BrushFromHex(0x21, 0x18, 0x26), BrushFromHex(0x5B, 0x3B, 0x6E));
        var headerGrid = new Grid { ColumnSpacing = 16 };
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        int overallTrendPct = farm.MarketTrendPercent;
        string trendSign = overallTrendPct >= 0 ? $"+{overallTrendPct}%" : $"{overallTrendPct}%";
        ulong rotRem = farm.MarketRotationRemainingAt(now);

        var infoStack = new StackPanel { Spacing = 4 };
        _marketCountdownText = new TextBlock
        {
            Text = $"🏪 Rotating Seed Market  •  Rotates in {FarmView.FormatDuration(rotRem)}",
            FontSize = 18,
            FontWeight = FontWeights.Bold,
        };
        infoStack.Children.Add(_marketCountdownText);
        infoStack.Children.Add(new TextBlock
        {
            Text = $"Market Price Trend: {trendSign}  •  Catalog Size: {farm.CropCatalogSize} crops (rotates autonomously every {FarmView.FormatDuration(farm.MarketRotationTicks)} via step-next-event)",
            FontSize = 13,
            Foreground = BrushFromHex(0xC2, 0xA9, 0xD1),
        });
        headerGrid.Children.Add(infoStack);

        var rotateBtn = new Button
        {
            Content = $"🔄 Rotate Market Now ({farm.ManualRotateCost} coins) (R)",
            IsEnabled = farm.CanRotateMarket,
        };
        rotateBtn.Click += (_, _) => ExecuteUserAction(_session.RotateMarketNow());
        Grid.SetColumn(rotateBtn, 1);
        headerGrid.Children.Add(rotateBtn);

        headerCard.Child = headerGrid;
        container.Children.Add(headerCard);

        // 3 Seed Listing Cards
        var listingsGrid = new Grid { ColumnSpacing = 14 };
        int count = Math.Max(1, farm.MarketListings.Count);
        for (int i = 0; i < count; i++)
        {
            listingsGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        }

        for (int i = 0; i < farm.MarketListings.Count; i++)
        {
            MarketListingView item = farm.MarketListings[i];
            Border card = CreateCardBorder(BrushFromHex(0x17, 0x21, 0x26), BrushFromHex(0x31, 0x57, 0x6B));
            var stack = new StackPanel { Spacing = 10 };

            stack.Children.Add(new TextBlock
            {
                Text = $"({i + 1})  {item.Icon}  {item.Id}",
                FontSize = 22,
                FontWeight = FontWeights.Bold,
            });

            string buyDesc = item.IsModified
                ? $"Buy: {item.BuyPrice} coins  (base {item.BaseBuyPrice}c)"
                : $"Buy: {item.BuyPrice} coins";
            stack.Children.Add(new TextBlock
            {
                Text = buyDesc,
                FontSize = 15,
                Foreground = BrushFromHex(0xF3, 0xC6, 0x4F),
            });

            stack.Children.Add(new TextBlock
            {
                Text = $"Sell: {item.SellPrice} coins  ({item.ProfitPerSeed:+#;-#;0} profit/seed)",
                FontSize = 14,
                Foreground = BrushFromHex(0x82, 0xDB, 0x9E),
            });

            string modLabel = item.TrendPercent >= 0
                ? $"📈 +{item.TrendPercent}% price modifier"
                : $"📉 {item.TrendPercent}% price modifier";
            stack.Children.Add(new TextBlock
            {
                Text = $"⏱ Grow Time: {FarmView.FormatDuration(item.GrowTimeTicks)}   •   {modLabel}",
                FontSize = 12,
                Foreground = BrushFromHex(0x97, 0xB3, 0xC2),
            });

            var btnRow = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            string seedId = item.Id;

            var buy1 = new Button
            {
                Content = $"Buy 1 ({item.BuyPrice}c)",
                IsEnabled = farm.Coins >= item.BuyPrice,
            };
            buy1.Click += (_, _) => ExecuteUserAction(_session.BuySeed(seedId, 1));
            btnRow.Children.Add(buy1);

            var buy5 = new Button
            {
                Content = $"Buy 5 ({item.BuyPrice * 5}c)",
                IsEnabled = farm.Coins >= item.BuyPrice * 5,
            };
            buy5.Click += (_, _) => ExecuteUserAction(_session.BuySeed(seedId, 5));
            btnRow.Children.Add(buy5);

            stack.Children.Add(btnRow);
            card.Child = stack;
            Grid.SetColumn(card, i);
            listingsGrid.Children.Add(card);
        }

        container.Children.Add(listingsGrid);
        return container;
    }

    private UIElement BuildQueueValidationTab()
    {
        var container = new StackPanel { Spacing = 16 };

        // Telemetry & Controls Card
        Border controlsCard = CreateCardBorder(BrushFromHex(0x18, 0x1E, 0x24), BrushFromHex(0x35, 0x4C, 0x63));
        var ctrlStack = new StackPanel { Spacing = 12 };

        ctrlStack.Children.Add(new TextBlock
        {
            Text = "⚡ Deterministic Command Queue & Authoritative Server Replay",
            FontSize = 18,
            FontWeight = FontWeights.Bold,
        });

        _queueTelemetryText = new TextBlock
        {
            Text = FormatQueueTelemetry(),
            TextWrapping = TextWrapping.Wrap,
            FontSize = 13,
            Foreground = BrushFromHex(0xA8, 0xC0, 0xD6),
        };
        ctrlStack.Children.Add(_queueTelemetryText);

        var actionsBar = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 10 };

        var validateBtn = new Button
        {
            Content = "✅ Validate Offline Queue on Server Sequencer",
            Background = BrushFromHex(0x2B, 0x6A, 0x43),
        };
        validateBtn.Click += (_, _) =>
        {
            ServerValidationReport report = _session.ValidateSessionOnAuthoritativeServer();
            ShowNotification(
                report.IsValid ? "Server Validation Passed" : "Server Validation Failed",
                report.Summary,
                report.IsValid ? InfoBarSeverity.Success : InfoBarSeverity.Error);
            RefreshAll();
        };
        actionsBar.Children.Add(validateBtn);

        foreach (StaticDataPackArtifact overlay in _session.Catalog.LiveOpsOverlays)
        {
            bool active = _session.IsOverlayActive(overlay.Id);
            string overlayId = overlay.Id;
            var liveOpsBtn = new Button
            {
                Content = active
                    ? $"{overlay.Icon} {overlay.Title} Overlay Active"
                    : $"{overlay.Icon} Apply Live-Ops '{overlay.Title}' Overlay",
                IsEnabled = !active,
            };
            liveOpsBtn.Click += (_, _) => ExecuteUserAction(_session.ApplyLiveOpsOverlay(overlayId));
            actionsBar.Children.Add(liveOpsBtn);
        }

        var snapBtn = new Button { Content = "📸 Create WGQS Snapshot" };
        snapBtn.Click += (_, _) =>
        {
            var snapDigest = _session.CreateCheckpointSnapshot();
            SaveArchiveQuietly();
            ShowNotification("Snapshot Created", $"WGQS state snapshot {snapDigest.ToHex()[..16]}… committed to queue.", InfoBarSeverity.Success);
            RefreshAll();
        };
        actionsBar.Children.Add(snapBtn);

        var newGameBtn = new Button { Content = "🔄 New Farm Session" };
        newGameBtn.Click += (_, _) =>
        {
            _session.StartNewSession((ulong)Random.Shared.NextInt64(1, long.MaxValue));
            SaveArchiveQuietly();
            ShowNotification("New Farm Initialized", $"Bootstrapped fresh WasmGameQueue session with {_session.CurrentFarm.Coins} coins and {_session.CurrentFarm.TotalPlots} plots.", InfoBarSeverity.Informational);
            RefreshAll();
        };
        actionsBar.Children.Add(newGameBtn);

        ctrlStack.Children.Add(actionsBar);
        controlsCard.Child = ctrlStack;
        container.Children.Add(controlsCard);

        // Recent WGQI / WGQO Command Log
        Border logCard = CreateCardBorder(BrushFromHex(0x14, 0x19, 0x17), BrushFromHex(0x28, 0x35, 0x2E));
        var logStack = new StackPanel { Spacing = 8 };
        logStack.Children.Add(new TextBlock
        {
            Text = $"Recent Queue Envelopes (showing latest {Math.Min(25, _session.ActivityLog.Count)} of {_session.ActivityLog.Count})",
            FontSize = 15,
            FontWeight = FontWeights.SemiBold,
        });

        foreach (QueueActivityEntry entry in _session.ActivityLog.TakeLast(25).Reverse())
        {
            string stepBadge = entry.SteppedAutonomousEvents > 0
                ? $" [+{entry.SteppedAutonomousEvents} step-next-event]"
                : string.Empty;
            string nextStr = entry.NextEventTick is ulong n ? $"next@{n}" : "quiescent";

            logStack.Children.Add(new TextBlock
            {
                Text = $"#{entry.Sequence:D3}  @t={entry.Tick,6}s  {entry.CommandSummary,-36} → {entry.Status}{stepBadge}  ({entry.DetailMessage}; {nextStr})",
                FontFamily = new FontFamily("Cascadia Mono, Consolas"),
                FontSize = 12,
                Foreground = entry.Status == WasmGameQueue.Protocol.OutcomeStatus.Applied
                    ? BrushFromHex(0xB8, 0xD4, 0xC1)
                    : BrushFromHex(0xF0, 0x98, 0x7D),
            });
        }

        logCard.Child = logStack;
        container.Children.Add(logCard);
        return container;
    }

    private void ExecuteUserAction((bool Success, string Message) outcome)
    {
        ShowNotification(
            outcome.Success ? "Action Applied" : "Rule Rejected (State Unchanged)",
            outcome.Message,
            outcome.Success ? InfoBarSeverity.Success : InfoBarSeverity.Warning);
        SaveArchiveQuietly();
        RefreshAll();
    }

    private void OnLiveTimerTick(Microsoft.UI.Dispatching.DispatcherQueueTimer sender, object args)
    {
        if (!_liveClockRunning)
        {
            return;
        }

        IReadOnlyList<string> notes = _session.TickRealTime(1);
        int readyNow = _session.CurrentFarm.Plots.Count(p => p.IsReadyAt(_session.DisplayTick));
        bool structuralChange = notes.Count > 0 || readyNow != _lastRenderedReadyCount;

        if (notes.Count > 0)
        {
            ShowNotification("Autonomous Farm Event", string.Join("  •  ", notes), InfoBarSeverity.Informational);
            SaveArchiveQuietly();
        }

        if (structuralChange)
        {
            if (_seedCombo?.IsDropDownOpen == true)
            {
                _pendingRebuildAfterDropDownClose = true;
                RefreshLiveClockInPlace();
            }
            else
            {
                RefreshAll();
            }
        }
        else
        {
            RefreshLiveClockInPlace();
        }
    }

    private void OnRootKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.H:
                ExecuteUserAction(_session.Harvest());
                e.Handled = true;
                break;
            case VirtualKey.N:
                ExecuteUserAction(_session.BuyPlot());
                e.Handled = true;
                break;
            case VirtualKey.S:
                ExecuteUserAction(_session.SellCrops());
                e.Handled = true;
                break;
            case VirtualKey.R:
                ExecuteUserAction(_session.RotateMarketNow());
                e.Handled = true;
                break;
            case VirtualKey.Number1 when _session.CurrentFarm.MarketListings.Count >= 1:
                ExecuteUserAction(_session.BuySeed(_session.CurrentFarm.MarketListings[0].Id, 1));
                e.Handled = true;
                break;
            case VirtualKey.Number2 when _session.CurrentFarm.MarketListings.Count >= 2:
                ExecuteUserAction(_session.BuySeed(_session.CurrentFarm.MarketListings[1].Id, 1));
                e.Handled = true;
                break;
            case VirtualKey.Number3 when _session.CurrentFarm.MarketListings.Count >= 3:
                ExecuteUserAction(_session.BuySeed(_session.CurrentFarm.MarketListings[2].Id, 1));
                e.Handled = true;
                break;
        }
    }

    private void ShowNotification(string title, string message, InfoBarSeverity severity)
    {
        _notificationBar.Title = title;
        _notificationBar.Message = message;
        _notificationBar.Severity = severity;
        _notificationBar.IsOpen = true;
    }

    private void SaveArchiveQuietly()
    {
        try
        {
            string? dir = Path.GetDirectoryName(_saveFilePath);
            if (dir is not null)
            {
                Directory.CreateDirectory(dir);
            }
            File.WriteAllBytes(_saveFilePath, _session.ExportPortableReplayArchive());
        }
        catch
        {
            // Non-fatal local autosave failure
        }
    }

    private void OnWindowClosed(object sender, WindowEventArgs args)
    {
        _liveTimer.Stop();
        SaveArchiveQuietly();
        _session.Dispose();
    }

    private void TryApplyBackdrop()
    {
        try
        {
            SystemBackdrop = new MicaBackdrop();
        }
        catch
        {
            // Fallback when Mica is unsupported on older hosts
        }
    }

    private void TryResizeWindow(int width, int height)
    {
        try
        {
            AppWindow.Resize(new SizeInt32(width, height));
        }
        catch
        {
            // Ignore windowing resize failure in headless environments
        }
    }

    private static void AddStatPill(Grid parent, int col, string label, TextBlock valueBlock, SolidColorBrush accent)
    {
        Border pill = CreateCardBorder(BrushFromHex(0x13, 0x1A, 0x16), BrushFromHex(0x27, 0x36, 0x2D));
        pill.Padding = new Thickness(12, 8, 12, 8);
        var stack = new StackPanel { Spacing = 2 };
        stack.Children.Add(new TextBlock
        {
            Text = label,
            FontSize = 10,
            FontWeight = FontWeights.Bold,
            Foreground = BrushFromHex(0x7B, 0x91, 0x83),
        });
        valueBlock.FontSize = 14;
        valueBlock.FontWeight = FontWeights.Bold;
        valueBlock.Foreground = accent;
        stack.Children.Add(valueBlock);
        pill.Child = stack;
        Grid.SetColumn(pill, col);
        parent.Children.Add(pill);
    }

    private static Border CreateCardBorder(SolidColorBrush background, SolidColorBrush border) =>
        new()
        {
            Background = background,
            BorderBrush = border,
            BorderThickness = new Thickness(1),
            CornerRadius = new CornerRadius(10),
            Padding = new Thickness(16),
        };

    private static SolidColorBrush BrushFromHex(byte r, byte g, byte b) =>
        new(Color.FromArgb(255, r, g, b));
}
