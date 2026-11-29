using GameComponentWorld;
using Types = GameComponentWorld.wit.Imports.wasmGameQueue.core.v0_1_0.ITypesImports;

namespace TermFarm2.Logic;

using CommandResult = Result<Types.CommandOutcome, Types.DomainRejection>;

internal static class Commands
{
    private static CommandResult Reject(string code, string message) =>
        CommandResult.Err(new Types.DomainRejection(code, message, VTree.Empty()));

    private static Types.DomainEvent Event(string kind, VTree payload) =>
        new(kind, payload.ToStructuredValue());

    public static CommandResult Apply(FarmSimulation sim, Types.DomainCommand cmd)
    {
        ulong now = cmd.clock.tick;
        var view = new ArenaView(cmd.payload);
        var events = new List<Types.DomainEvent>();
        string actionMessage;
        CommandResult? rejection;

        switch (cmd.commandKind)
        {
            case "farm.inspect":
                sim.CurrentTick = now;
                actionMessage = "";
                rejection = null;
                break;
            case "market.buy":
                rejection = Buy(sim, view, now, events, out actionMessage);
                break;
            case "market.rotate":
                rejection = Rotate(sim, now, events, out actionMessage);
                break;
            case "farm.plant":
                rejection = Plant(sim, view, now, events, out actionMessage);
                break;
            case "farm.harvest":
                rejection = Harvest(sim, view, now, events, out actionMessage);
                break;
            case "inventory.sell":
                rejection = Sell(sim, view, now, events, out actionMessage);
                break;
            case "farm.buy-plot":
                rejection = BuyPlot(sim, now, events, out actionMessage);
                break;
            default:
                return Reject("UnknownCommand", Msg.F($"Unknown command '{cmd.commandKind}'."));
        }

        if (rejection is { } rejected) return rejected;

        return CommandResult.Ok(new Types.CommandOutcome(
            sim.BuildFarmView(now, actionMessage),
            events,
            sim.ComputeSchedule(now)));
    }

    private static CommandResult? Buy(
        FarmSimulation sim, ArenaView view, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        if (view.IsEmpty) return Reject("InvalidPayload", "Missing market.buy payload.");
        if (view.FieldStr(0, "seed_id") is not { } seedId) return Reject("MissingSeedId", "Missing 'seed_id' field.");
        uint amount = view.FieldU32(0, "amount") ?? 1;

        if (amount == 0) return Reject("InvalidAmount", "Amount must be greater than 0.");
        if (!sim.Crops.TryGetValue(seedId, out CropDef? crop)) return Reject("UnknownSeed", Msg.F($"Unknown seed: {seedId}"));
        if (!sim.Market.AvailableSeeds.Contains(seedId))
            return Reject("SeedNotAvailable", Msg.F($"Seed '{seedId}' is not in the current market rotation."));

        uint unitPrice = sim.BuyPrice(seedId) ?? 0;
        ulong total = (ulong)unitPrice * amount;
        if (total > uint.MaxValue) return Reject("PriceOverflow", "Purchase total overflowed.");
        uint totalPrice = (uint)total;
        if (sim.Coins < totalPrice)
            return Reject("InsufficientCoins", Msg.F($"Not enough coins: need {totalPrice}, have {sim.Coins}."));

        sim.Coins -= totalPrice;
        sim.SeedInventory[seedId] = (sim.SeedInventory.TryGetValue(seedId, out uint owned) ? owned : 0) + amount;
        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;

        message = Msg.F($"Bought {amount}x {crop.Icon} {seedId} seeds for {totalPrice} coins.");
        events.Add(Event("seed.bought", VTree.Map(
            ("amount", VTree.U32(amount)),
            ("icon", VTree.Str(crop.Icon)),
            ("message", VTree.Str(message)),
            ("seed_id", VTree.Str(seedId)),
            ("total_price", VTree.U32(totalPrice)),
            ("unit_price", VTree.U32(unitPrice)))));
        return null;
    }

    private static CommandResult? Rotate(
        FarmSimulation sim, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        uint cost = sim.Economy.ManualRotateCost;
        if (sim.Coins < cost)
            return Reject("InsufficientCoins", Msg.F($"Need {cost} coins to rotate the market, have {sim.Coins}."));

        sim.Coins -= cost;
        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;
        sim.GenerateMarket(now);

        message = Msg.F($"Market rotated for {cost} coins with fresh seeds and prices!");
        events.Add(Event("market.rotated", VTree.Map(
            ("available_seeds", VTree.Seq(sim.Market.AvailableSeeds.Select(VTree.Str))),
            ("message", VTree.Str(message)),
            ("paid_coins", VTree.U32(cost)),
            ("tick", VTree.U64(now)))));
        return null;
    }

    private static CommandResult? Plant(
        FarmSimulation sim, ArenaView view, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        if (view.IsEmpty) return Reject("InvalidPayload", "Missing farm.plant payload.");
        if (view.FieldStr(0, "seed_id") is not { } seedId) return Reject("MissingSeedId", "Missing 'seed_id' field.");
        uint? requestedPlot = view.FieldU32(0, "plot_index");

        if (!sim.Crops.TryGetValue(seedId, out CropDef? crop)) return Reject("UnknownSeed", Msg.F($"Unknown seed: {seedId}"));

        uint owned = sim.SeedInventory.TryGetValue(seedId, out uint o) ? o : 0;
        if (owned == 0) return Reject("NoSeedsOwned", Msg.F($"You don't have any {seedId} seeds."));

        int plotIdx;
        if (requestedPlot is { } idx)
        {
            if (idx >= sim.Plots.Count) return Reject("InvalidPlotIndex", "Plot index out of range.");
            if (sim.Plots[(int)idx].Planted is not null) return Reject("PlotOccupied", "Selected plot is already occupied.");
            plotIdx = (int)idx;
        }
        else
        {
            plotIdx = sim.Plots.FindIndex(p => p.Planted is null);
            if (plotIdx < 0)
                return Reject("NoAvailablePlots", "No available plots. Harvest crops or purchase a new plot.");
        }

        ulong readyAt = Numeric.SaturatingAdd(now, crop.GrowTime);
        sim.Plots[plotIdx].Planted = new PlantedCrop
        {
            CropId = seedId,
            PlantedAt = now,
            ReadyAt = readyAt,
            MaturedNotified = crop.GrowTime == 0,
        };

        if (owned == 1) sim.SeedInventory.Remove(seedId);
        else sim.SeedInventory[seedId] = owned - 1;
        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;

        message = Msg.F($"Planted {crop.Icon} {seedId} on Plot #{plotIdx + 1}.");
        events.Add(Event("crop.planted", VTree.Map(
            ("icon", VTree.Str(crop.Icon)),
            ("message", VTree.Str(message)),
            ("plot_index", VTree.U32((uint)plotIdx)),
            ("ready_at", VTree.U64(readyAt)),
            ("seed_id", VTree.Str(seedId)))));
        return null;
    }

    private static CommandResult? Harvest(
        FarmSimulation sim, ArenaView view, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        uint? requestedPlot = view.IsEmpty ? null : view.FieldU32(0, "plot_index");
        var harvested = new SortedDictionary<string, uint>(StringComparer.Ordinal);

        void Collect(string cropId)
        {
            sim.CropInventory[cropId] = (sim.CropInventory.TryGetValue(cropId, out uint q) ? q : 0) + 1;
            harvested[cropId] = (harvested.TryGetValue(cropId, out uint h) ? h : 0) + 1;
        }

        if (requestedPlot is { } idx)
        {
            if (idx >= sim.Plots.Count) return Reject("InvalidPlotIndex", "Plot index out of range.");
            if (sim.Plots[(int)idx].Planted is not { } p) return Reject("PlotEmpty", "Plot has no planted crop.");
            if (now < p.ReadyAt) return Reject("CropNotReady", "Crop is still growing.");
            sim.Plots[(int)idx].Planted = null;
            Collect(p.CropId);
        }
        else
        {
            foreach (PlotState plot in sim.Plots)
            {
                if (plot.Planted is { } p && now >= p.ReadyAt)
                {
                    plot.Planted = null;
                    Collect(p.CropId);
                }
            }
        }

        if (harvested.Count == 0) return Reject("NothingToHarvest", "No mature crops ready to harvest.");

        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;

        var parts = new List<string>(harvested.Count);
        foreach ((string cid, uint qty) in harvested)
        {
            string icon = sim.Crops.TryGetValue(cid, out CropDef? c) ? c.Icon : "🌾";
            string part = Msg.F($"+{qty} {icon} {cid}");
            parts.Add(part);
            events.Add(Event("crop.harvested", VTree.Map(
                ("amount", VTree.U32(qty)),
                ("crop_id", VTree.Str(cid)),
                ("icon", VTree.Str(icon)),
                ("message", VTree.Str(part)))));
        }

        string joined = string.Join(", ", parts);
        message = Msg.F($"Harvested {joined}!");
        return null;
    }

    private static CommandResult? Sell(
        FarmSimulation sim, ArenaView view, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        string? targetCrop = view.IsEmpty ? null : view.FieldStr(0, "crop_id");
        uint requestedAmount = view.IsEmpty ? 0 : view.FieldU32(0, "amount") ?? 0;
        uint soldItems = 0, soldCoins = 0;

        void RecordSale(string cid, uint qty, uint unit, uint earned)
        {
            sim.Coins = Numeric.SaturatingAdd(sim.Coins, earned);
            soldItems = Numeric.SaturatingAdd(soldItems, qty);
            soldCoins = Numeric.SaturatingAdd(soldCoins, earned);
            events.Add(Event("crop.sold", VTree.Map(
                ("amount", VTree.U32(qty)),
                ("crop_id", VTree.Str(cid)),
                ("message", VTree.Str(Msg.F($"Sold {qty}x {cid} for {earned} coins."))),
                ("total_coins", VTree.U32(earned)),
                ("unit_price", VTree.U32(unit)))));
        }

        if (targetCrop is { } crop)
        {
            uint owned = sim.CropInventory.TryGetValue(crop, out uint o) ? o : 0;
            if (owned == 0) return Reject("NoCropsToSell", Msg.F($"You have no '{crop}' to sell."));
            uint sellQty = requestedAmount == 0 ? owned : requestedAmount;
            if (sellQty > owned) return Reject("InsufficientCrops", Msg.F($"Cannot sell {sellQty}x {crop}; only own {owned}."));

            uint unit = sim.SellPrice(crop) ?? 1;
            RecordSale(crop, sellQty, unit, Numeric.SaturatingMul(unit, sellQty));
            if (sellQty == owned) sim.CropInventory.Remove(crop);
            else sim.CropInventory[crop] = owned - sellQty;
        }
        else
        {
            if (sim.CropInventory.Count == 0) return Reject("NoCropsToSell", "You don't have any crops to sell.");
            var allOwned = sim.CropInventory.ToList();
            sim.CropInventory.Clear();
            foreach ((string cid, uint qty) in allOwned)
            {
                uint unit = sim.SellPrice(cid) ?? 1;
                RecordSale(cid, qty, unit, Numeric.SaturatingMul(unit, qty));
            }
        }

        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;
        message = Msg.F($"Sold {soldItems} crop(s) for {soldCoins} coins!");
        return null;
    }

    private static CommandResult? BuyPlot(
        FarmSimulation sim, ulong now, List<Types.DomainEvent> events, out string message)
    {
        message = "";
        uint price = sim.NextPlotPrice();
        if (sim.Coins < price)
            return Reject("InsufficientCoins", Msg.F($"Need {price} coins for plot #{sim.Plots.Count + 1}, have {sim.Coins}."));

        sim.Coins -= price;
        sim.Plots.Add(new PlotState());
        sim.CurrentTick = now;
        sim.EconomyAppliedToGenesis = true;

        message = Msg.F($"Purchased Plot #{sim.Plots.Count} for {price} coins!");
        events.Add(Event("plot.purchased", VTree.Map(
            ("message", VTree.Str(message)),
            ("paid_coins", VTree.U32(price)),
            ("total_plots", VTree.U32((uint)sim.Plots.Count)))));
        return null;
    }
}

