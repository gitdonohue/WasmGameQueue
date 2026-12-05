using TermFarm2.Logic;
using M = TermFarm2.Logic.Model;
using Types = GameComponentWorld.wit.Imports.wasmGameQueue.core.v0_1_0.ITypesImports;

namespace GameComponentWorld.wit.Exports.wasmGameQueue.core.v0_1_0;

using ScheduleResult = Result<Types.EventSchedule, Types.LifecycleFailure>;

public sealed class GuestLogicExportsImpl : IGuestLogicExports
{
    private static FarmSimulation _sim = new();

    private static ScheduleResult Fail(string code, string message) =>
        ScheduleResult.Err(new Types.LifecycleFailure(code, message));

    public static Types.ComponentDescriptor Describe() =>
        new("termfarm2", new Types.Semver(1, 0, 0), new Types.Semver(1, 0, 0));

    public static ScheduleResult InitSession(Types.SessionInit config)
    {
        var sim = new FarmSimulation
        {
            SessionId = config.sessionId,
            Rng = new DeterministicRng(config.initialSeed),
            CurrentTick = config.clock.tick,
        };
        sim.Market.LastRotationTick = config.clock.tick;
        _sim = sim;
        return ScheduleResult.Ok(sim.ComputeSchedule(config.clock.tick));
    }

    public static ScheduleResult ApplyStaticData(Types.LogicalClock clock, Types.StaticDataPack pack)
    {
        FarmSimulation sim = _sim;
        sim.CurrentTick = clock.tick;

        switch (pack.@namespace)
        {
            case "termfarm.crops":
            {
                if (!M.CropCatalog.TryDecode(pack.payload, out M.CropCatalog catalog, out M.ModelError error))
                    return Fail("InvalidCropsPayload", error.Message);

                if (pack.mode == Types.DataLoadMode.REPLACE_ALL) sim.Crops.Clear();
                foreach (M.CropDef crop in catalog.Crops)
                {
                    sim.Crops[crop.Id] = new CropDef(crop.Id, crop.Icon ?? "🌱", crop.GrowTime, crop.BaseBuyPrice, crop.BaseSellPrice);
                }

                bool needsMarket = sim.Market.AvailableSeeds.Count == 0
                    || sim.Market.AvailableSeeds.Any(s => !sim.Crops.ContainsKey(s));
                if (needsMarket) sim.GenerateMarket(clock.tick);
                break;
            }

            case "termfarm.economy":
            {
                if (!M.EconomyConfig.TryDecode(pack.payload, out M.EconomyConfig config, out M.ModelError error))
                    return Fail("InvalidEconomyPayload", error.Message);

                if (pack.mode == Types.DataLoadMode.REPLACE_ALL) sim.Economy = new EconomyConfig();
                EconomyConfig e = sim.Economy;

                if (config.StartingCoins is { } startingCoins) e.StartingCoins = startingCoins;
                if (config.InitialPlots is { } initialPlots) e.InitialPlots = Math.Max(initialPlots, 1u);
                if (config.BasePlotPrice is { } basePlotPrice) e.BasePlotPrice = basePlotPrice;
                if (config.PlotPriceGrowth is { } growth) e.PlotPriceGrowth = growth;
                if (config.MarketRotationTicks is { } rotation) e.MarketRotationTicks = Math.Max(rotation, 1UL);
                if (config.MarketMaxItems is { } maxItems) e.MarketMaxItems = Math.Max(maxItems, 1u);
                if (config.ManualRotateCost is { } rotateCost) e.ManualRotateCost = rotateCost;
                if (config.MinModifier is { } minMod) e.MinModifier = minMod;
                if (config.MaxModifier is { } maxMod) e.MaxModifier = maxMod;

                if (!sim.EconomyAppliedToGenesis && clock.tick == 0)
                {
                    sim.Coins = e.StartingCoins;
                    sim.ResetPlotsToInitial();
                    sim.EconomyAppliedToGenesis = true;
                    if (sim.Crops.Count > 0) sim.GenerateMarket(clock.tick);
                }

                break;
            }

            default:
                return Fail("UnknownStaticDataNamespace", Msg.F($"Unrecognized static data namespace '{pack.@namespace}'."));
        }

        return ScheduleResult.Ok(sim.ComputeSchedule(clock.tick));
    }

    public static ScheduleResult RemoveStaticData(Types.LogicalClock clock, string @namespace)
    {
        FarmSimulation sim = _sim;
        sim.CurrentTick = clock.tick;
        switch (@namespace)
        {
            case "termfarm.crops": sim.Crops.Clear(); break;
            case "termfarm.economy": sim.Economy = new EconomyConfig(); break;
        }

        return ScheduleResult.Ok(sim.ComputeSchedule(clock.tick));
    }

    public static Result<Types.TickOutcome, Types.LifecycleFailure> StepNextEvent(ulong tick)
    {
        FarmSimulation sim = _sim;
        sim.CurrentTick = tick;
        var events = new List<Types.DomainEvent>();

        for (int idx = 0; idx < sim.Plots.Count; idx++)
        {
            if (sim.Plots[idx].Planted is { MaturedNotified: false } planted && tick >= planted.ReadyAt)
            {
                planted.MaturedNotified = true;
                string icon = sim.Crops.TryGetValue(planted.CropId, out CropDef? c) ? c.Icon : "🌾";
                string msg = Msg.F($"[Tick {tick}s] {icon} {planted.CropId} on Plot #{idx + 1} is ready to harvest!");
                events.Add(Commands.Emit(new M.Event.CropMatured(new M.CropMatured(
                    CropId: planted.CropId,
                    Icon: icon,
                    PlotIndex: (uint)idx,
                    Message: msg))));
            }
        }

        if (sim.Crops.Count > 0 && sim.Economy.MarketRotationTicks > 0)
        {
            ulong nextRot = Numeric.SaturatingAdd(sim.Market.LastRotationTick, sim.Economy.MarketRotationTicks);
            if (tick >= nextRot)
            {
                sim.GenerateMarket(tick);
                string msg = Msg.F($"[Tick {tick}s] Market rotated with new seeds and prices!");
                events.Add(Commands.Emit(new M.Event.MarketRotated(new M.MarketRotated(
                    AvailableSeeds: [.. sim.Market.AvailableSeeds],
                    Tick: tick,
                    PaidCoins: null,
                    Message: msg))));
            }
        }

        return Result<Types.TickOutcome, Types.LifecycleFailure>.Ok(
            new Types.TickOutcome(events, sim.ComputeSchedule(tick)));
    }

    public static Result<Types.CommandOutcome, Types.DomainRejection> ApplyCommand(Types.DomainCommand cmd) =>
        Commands.Apply(_sim, cmd);

    public static Types.Sha256Digest ComputeStateHash() => StateHash.Of(_sim.ToStructuredState());

    public static Result<Types.StateSnapshot, Types.LifecycleFailure> ExportState(ulong tick)
    {
        FarmSimulation sim = _sim;
        sim.CurrentTick = tick;
        Types.StructuredValue state = sim.ToStructuredState();

        return Result<Types.StateSnapshot, Types.LifecycleFailure>.Ok(new Types.StateSnapshot(
            new Types.Semver(1, 0, 0),
            tick,
            sim.ComputeSchedule(tick),
            StateHash.Of(state),
            state,
            []));
    }

    public static ScheduleResult ImportState(Types.StateSnapshot snapshot) =>
        Restore(snapshot.tick, snapshot.structuredState);

    public static ScheduleResult MigrateState(
        Types.LogicalClock clock,
        Types.Semver fromLogicVersion,
        Types.StateSnapshot priorState,
        Types.StructuredValue migrationParams) =>
        Restore(clock.tick, priorState.structuredState);

    private static ScheduleResult Restore(ulong tick, Types.StructuredValue state)
    {
        var view = new ArenaView(state);
        if (view.IsEmpty) return Fail("EmptySnapshotState", "Cannot restore empty structured state.");

        FarmSimulation sim = _sim;
        sim.CurrentTick = tick;
        sim.SessionId = view.FieldStr(0, "session_id") ?? "";
        sim.Coins = view.FieldU32(0, "coins") ?? 0;
        sim.EconomyAppliedToGenesis = view.FieldBool(0, "economy_applied") ?? true;

        if (view.FieldSeq(0, "rng") is { Length: 4 } rng)
        {
            for (int k = 0; k < 4; k++) sim.Rng.S[k] = view.U64(rng[k]) ?? 0;
        }

        sim.Plots.Clear();
        if (view.FieldSeq(0, "plots") is { } plots)
        {
            foreach (uint p in plots)
            {
                if (view.FieldBool(p, "has_crop") ?? false)
                {
                    sim.Plots.Add(new PlotState
                    {
                        Planted = new PlantedCrop
                        {
                            CropId = view.FieldStr(p, "crop_id") ?? "",
                            PlantedAt = view.FieldU64(p, "planted_at") ?? 0,
                            ReadyAt = view.FieldU64(p, "ready_at") ?? 0,
                            MaturedNotified = view.FieldBool(p, "matured_notified") ?? false,
                        },
                    });
                }
                else
                {
                    sim.Plots.Add(new PlotState());
                }
            }
        }

        RestoreInventory(view, "seed_inventory", sim.SeedInventory);
        RestoreInventory(view, "crop_inventory", sim.CropInventory);

        sim.Market.LastRotationTick = view.FieldU64(0, "last_rotation_tick") ?? 0;
        sim.Market.AvailableSeeds.Clear();
        if (view.FieldSeq(0, "available_seeds") is { } avail)
        {
            foreach (uint a in avail)
            {
                if (view.Str(a) is { } s) sim.Market.AvailableSeeds.Add(s);
            }
        }

        sim.Market.PriceModifiers.Clear();
        if (view.FieldSeq(0, "price_modifiers") is { } mods)
        {
            foreach (uint m in mods)
            {
                if (view.FieldStr(m, "id") is { } id && view.FieldF64(m, "modifier") is { } value)
                {
                    sim.Market.PriceModifiers[id] = value;
                }
            }
        }

        return ScheduleResult.Ok(sim.ComputeSchedule(tick));
    }

    private static void RestoreInventory(ArenaView view, string field, SortedDictionary<string, uint> target)
    {
        target.Clear();
        if (view.FieldSeq(0, field) is not { } entries) return;
        foreach (uint e in entries)
        {
            if (view.FieldStr(e, "id") is { } id && view.FieldU32(e, "amount") is { } amount)
            {
                target[id] = amount;
            }
        }
    }
}

