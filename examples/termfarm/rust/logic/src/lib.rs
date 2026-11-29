use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::BTreeMap;

wit_bindgen::generate!({
    path: "../../../../wit",
    world: "game-component",
});

use exports::wasm_game_queue::core::guest_logic::Guest;
use wasm_game_queue::core::types::{
    CommandOutcome, ComponentDescriptor, DataLoadMode, DomainCommand, DomainEvent,
    DomainRejection, EventSchedule, FieldEntry, LifecycleFailure, LogicalClock, ScalarValue,
    Semver, SessionInit, Sha256Digest, StateSnapshot, StaticDataPack, StructuredValue,
    TickOutcome, ValueNode,
};

const CANONICAL_NAN_F64_BITS: u64 = 0x7ff8_0000_0000_0000;

fn canonicalize_f64(v: f64) -> f64 {
    if v.is_nan() {
        f64::from_bits(CANONICAL_NAN_F64_BITS)
    } else {
        v
    }
}

/// Deterministic SplitMix64 + Xoshiro256** PRNG (zero OS entropy, fully snapshot-serializable).
#[derive(Clone, Debug)]
struct DeterministicRng {
    s: [u64; 4],
}

impl DeterministicRng {
    fn from_seed(seed: u64) -> Self {
        let mut z = seed;
        let mut next_sm = || {
            z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^ (x >> 31)
        };
        Self {
            s: [next_sm(), next_sm(), next_sm(), next_sm()],
        }
    }

    fn next_u64(&mut self) -> u64 {
        let result = (self.s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Unbiased bounded integer in `[0, bound)`.
    fn next_bounded(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        let b = bound as u64;
        let threshold = b.wrapping_neg() % b;
        loop {
            let x = self.next_u64();
            let m = (x as u128).wrapping_mul(b as u128);
            let l = m as u64;
            if l >= threshold {
                return (m >> 64) as usize;
            }
        }
    }

    /// Deterministic uniform f64 in `[min, max]`.
    fn next_f64_range(&mut self, min: f64, max: f64) -> f64 {
        let unit = ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
        canonicalize_f64(min + unit * (max - min))
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.next_bounded(i + 1);
            slice.swap(i, j);
        }
    }
}

#[derive(Clone, Debug)]
struct CropDef {
    id: String,
    icon: String,
    grow_time: u64,
    base_buy_price: u32,
    base_sell_price: u32,
}

#[derive(Clone, Debug)]
struct EconomyConfig {
    starting_coins: u32,
    initial_plots: u32,
    base_plot_price: f64,
    plot_price_growth: f64,
    market_rotation_ticks: u64,
    market_max_items: u32,
    manual_rotate_cost: u32,
    min_modifier: f64,
    max_modifier: f64,
}

impl Default for EconomyConfig {
    fn default() -> Self {
        Self {
            starting_coins: 150,
            initial_plots: 3,
            base_plot_price: 100.0,
            plot_price_growth: 1.5,
            market_rotation_ticks: 4 * 60 * 60, // 14,400 ticks (4 hours at 1 tick/sec)
            market_max_items: 3,
            manual_rotate_cost: 350,
            min_modifier: 0.7,
            max_modifier: 1.3,
        }
    }
}

#[derive(Clone, Debug)]
struct PlantedCrop {
    crop_id: String,
    planted_at: u64,
    ready_at: u64,
    matured_notified: bool,
}

#[derive(Clone, Debug, Default)]
struct PlotState {
    planted: Option<PlantedCrop>,
}

#[derive(Clone, Debug, Default)]
struct MarketState {
    available_seeds: Vec<String>,
    price_modifiers: BTreeMap<String, f64>,
    last_rotation_tick: u64,
}

struct FarmSimulation {
    session_id: String,
    rng: DeterministicRng,
    economy: EconomyConfig,
    economy_applied_to_genesis: bool,
    crops: BTreeMap<String, CropDef>,
    coins: u32,
    plots: Vec<PlotState>,
    seed_inventory: BTreeMap<String, u32>,
    crop_inventory: BTreeMap<String, u32>,
    market: MarketState,
    current_tick: u64,
}

impl Default for FarmSimulation {
    fn default() -> Self {
        let econ = EconomyConfig::default();
        Self {
            session_id: String::new(),
            rng: DeterministicRng::from_seed(0),
            coins: econ.starting_coins,
            plots: (0..econ.initial_plots).map(|_| PlotState::default()).collect(),
            economy: econ,
            economy_applied_to_genesis: false,
            crops: BTreeMap::new(),
            seed_inventory: BTreeMap::new(),
            crop_inventory: BTreeMap::new(),
            market: MarketState::default(),
            current_tick: 0,
        }
    }
}

impl FarmSimulation {
    fn next_plot_price(&self) -> u32 {
        let count = self.plots.len() as i32;
        let base_plots = self.economy.initial_plots as i32;
        let exp = (count - base_plots).max(0) as u32;
        let mut factor = 1.0_f64;
        for _ in 0..exp {
            factor *= self.economy.plot_price_growth;
        }
        ((self.economy.base_plot_price * factor) as u32).max(1)
    }

    fn buy_price(&self, crop_id: &str) -> Option<u32> {
        let crop = self.crops.get(crop_id)?;
        let modifier = self
            .market
            .price_modifiers
            .get(crop_id)
            .copied()
            .unwrap_or(1.0);
        Some(((crop.base_buy_price as f64) * modifier).max(1.0) as u32)
    }

    fn sell_price(&self, crop_id: &str) -> Option<u32> {
        let crop = self.crops.get(crop_id)?;
        let modifier = self
            .market
            .price_modifiers
            .get(crop_id)
            .copied()
            .unwrap_or(1.0);
        Some(((crop.base_sell_price as f64) * modifier).max(1.0) as u32)
    }

    fn market_trend(&self) -> f64 {
        if self.market.price_modifiers.is_empty() {
            return 0.0;
        }
        let sum: f64 = self.market.price_modifiers.values().copied().sum();
        canonicalize_f64(sum / (self.market.price_modifiers.len() as f64) - 1.0)
    }

    fn generate_market(&mut self, tick: u64) {
        if self.crops.is_empty() {
            self.market = MarketState {
                available_seeds: Vec::new(),
                price_modifiers: BTreeMap::new(),
                last_rotation_tick: tick,
            };
            return;
        }

        let mut all_ids: Vec<String> = self.crops.keys().cloned().collect();
        self.rng.shuffle(&mut all_ids);
        let take_count = (self.economy.market_max_items as usize).min(all_ids.len());
        let selection: Vec<String> = all_ids.into_iter().take(take_count).collect();

        // Roll modifiers in selection order (matching indium114/termfarm market.rs)
        let mut modifiers = BTreeMap::new();
        for seed in &selection {
            let m = self
                .rng
                .next_f64_range(self.economy.min_modifier, self.economy.max_modifier);
            modifiers.insert(seed.clone(), m);
        }

        self.market = MarketState {
            available_seeds: selection,
            price_modifiers: modifiers,
            last_rotation_tick: tick,
        };
    }

    fn compute_schedule(&self, now_tick: u64) -> EventSchedule {
        let mut earliest: Option<u64> = None;

        // 1. Next market rotation (when crop catalog is hydrated)
        if !self.crops.is_empty() && self.economy.market_rotation_ticks > 0 {
            let rot_tick = self
                .market
                .last_rotation_tick
                .saturating_add(self.economy.market_rotation_ticks);
            earliest = Some(earliest.map_or(rot_tick, |e| e.min(rot_tick)));
        }

        // 2. Earliest un-notified growing crop maturation
        for plot in &self.plots {
            if let Some(ref planted) = plot.planted {
                if !planted.matured_notified {
                    earliest = Some(earliest.map_or(planted.ready_at, |e| e.min(planted.ready_at)));
                }
            }
        }

        match earliest {
            Some(target) => EventSchedule::AfterTicks(target.saturating_sub(now_tick)),
            None => EventSchedule::NoneScheduled,
        }
    }

    fn build_farm_view(&self, now_tick: u64) -> StructuredValue {
        let mut plots_trees = Vec::with_capacity(self.plots.len());
        let mut ready_count = 0u32;
        let mut growing_count = 0u32;

        for (idx, plot) in self.plots.iter().enumerate() {
            match &plot.planted {
                Some(p) => {
                    let icon = self
                        .crops
                        .get(&p.crop_id)
                        .map(|c| c.icon.as_str())
                        .unwrap_or("🌱");
                    let grow_time = p.ready_at.saturating_sub(p.planted_at);
                    let is_ready = now_tick >= p.ready_at;
                    if is_ready {
                        ready_count += 1;
                    } else {
                        growing_count += 1;
                    }

                    plots_trees.push(VTree::map(vec![
                        ("crop_id", VTree::Str(p.crop_id.clone())),
                        ("grow_time", VTree::U64(grow_time)),
                        ("icon", VTree::Str(icon.to_string())),
                        ("index", VTree::U32(idx as u32)),
                        ("is_empty", VTree::Bool(false)),
                        ("is_ready", VTree::Bool(is_ready)),
                        ("planted_at", VTree::U64(p.planted_at)),
                        ("ready_at", VTree::U64(p.ready_at)),
                    ]));
                }
                None => {
                    plots_trees.push(VTree::map(vec![
                        ("index", VTree::U32(idx as u32)),
                        ("is_empty", VTree::Bool(true)),
                        ("is_ready", VTree::Bool(false)),
                    ]));
                }
            }
        }

        let mut seed_trees = Vec::new();
        let mut total_seeds = 0u32;
        for (id, &qty) in &self.seed_inventory {
            if qty > 0 {
                total_seeds += qty;
                let icon = self.crops.get(id).map(|c| c.icon.as_str()).unwrap_or("🌱");
                seed_trees.push(VTree::map(vec![
                    ("amount", VTree::U32(qty)),
                    ("icon", VTree::Str(icon.to_string())),
                    ("id", VTree::Str(id.clone())),
                ]));
            }
        }

        let mut crop_trees = Vec::new();
        let mut total_crops = 0u32;
        for (id, &qty) in &self.crop_inventory {
            if qty > 0 {
                total_crops += qty;
                let icon = self.crops.get(id).map(|c| c.icon.as_str()).unwrap_or("🌾");
                let sell = self.sell_price(id).unwrap_or(0);
                crop_trees.push(VTree::map(vec![
                    ("amount", VTree::U32(qty)),
                    ("icon", VTree::Str(icon.to_string())),
                    ("id", VTree::Str(id.clone())),
                    ("unit_sell_price", VTree::U32(sell)),
                ]));
            }
        }

        let mut market_trees = Vec::new();
        for seed_id in &self.market.available_seeds {
            if let Some(crop) = self.crops.get(seed_id) {
                let modifier = self
                    .market
                    .price_modifiers
                    .get(seed_id)
                    .copied()
                    .unwrap_or(1.0);
                let buy = self.buy_price(seed_id).unwrap_or(crop.base_buy_price);
                let sell = self.sell_price(seed_id).unwrap_or(crop.base_sell_price);
                market_trees.push(VTree::map(vec![
                    ("base_buy_price", VTree::U32(crop.base_buy_price)),
                    ("base_sell_price", VTree::U32(crop.base_sell_price)),
                    ("buy_price", VTree::U32(buy)),
                    ("grow_time", VTree::U64(crop.grow_time)),
                    ("icon", VTree::Str(crop.icon.clone())),
                    ("id", VTree::Str(crop.id.clone())),
                    ("modifier", VTree::F64(canonicalize_f64(modifier))),
                    ("sell_price", VTree::U32(sell)),
                ]));
            }
        }

        let next_rotation_tick = if !self.crops.is_empty() {
            self.market
                .last_rotation_tick
                .saturating_add(self.economy.market_rotation_ticks)
        } else {
            0
        };

        VTree::map(vec![
            ("coins", VTree::U32(self.coins)),
            ("crop_catalog_size", VTree::U32(self.crops.len() as u32)),
            ("crops", VTree::Seq(crop_trees)),
            ("growing_crops", VTree::U32(growing_count)),
            ("manual_rotate_cost", VTree::U32(self.economy.manual_rotate_cost)),
            ("market_listings", VTree::Seq(market_trees)),
            ("market_trend", VTree::F64(self.market_trend())),
            ("next_market_rotation_tick", VTree::U64(next_rotation_tick)),
            ("next_plot_price", VTree::U32(self.next_plot_price())),
            ("plots", VTree::Seq(plots_trees)),
            ("ready_to_harvest", VTree::U32(ready_count)),
            ("seeds", VTree::Seq(seed_trees)),
            ("tick", VTree::U64(now_tick)),
            ("total_crops", VTree::U32(total_crops)),
            ("total_plots", VTree::U32(self.plots.len() as u32)),
            ("total_seeds", VTree::U32(total_seeds)),
        ])
        .into_structured_value()
    }

    fn compute_sha256(&self) -> Sha256Digest {
        let mut h = Sha256::new();
        h.update(b"TERMFARM-STATE\x01");
        h.update((self.session_id.len() as u32).to_le_bytes());
        h.update(self.session_id.as_bytes());
        for word in self.rng.s {
            h.update(word.to_le_bytes());
        }
        h.update(self.coins.to_le_bytes());
        h.update(self.current_tick.to_le_bytes());
        h.update((self.economy_applied_to_genesis as u8).to_le_bytes());

        h.update((self.plots.len() as u32).to_le_bytes());
        for plot in &self.plots {
            match &plot.planted {
                Some(p) => {
                    h.update([1u8]);
                    h.update((p.crop_id.len() as u32).to_le_bytes());
                    h.update(p.crop_id.as_bytes());
                    h.update(p.planted_at.to_le_bytes());
                    h.update(p.ready_at.to_le_bytes());
                    h.update([p.matured_notified as u8]);
                }
                None => h.update([0u8]),
            }
        }

        h.update((self.seed_inventory.len() as u32).to_le_bytes());
        for (k, &v) in &self.seed_inventory {
            h.update((k.len() as u32).to_le_bytes());
            h.update(k.as_bytes());
            h.update(v.to_le_bytes());
        }

        h.update((self.crop_inventory.len() as u32).to_le_bytes());
        for (k, &v) in &self.crop_inventory {
            h.update((k.len() as u32).to_le_bytes());
            h.update(k.as_bytes());
            h.update(v.to_le_bytes());
        }

        h.update(self.market.last_rotation_tick.to_le_bytes());
        h.update((self.market.available_seeds.len() as u32).to_le_bytes());
        for s in &self.market.available_seeds {
            h.update((s.len() as u32).to_le_bytes());
            h.update(s.as_bytes());
        }
        h.update((self.market.price_modifiers.len() as u32).to_le_bytes());
        for (k, &m) in &self.market.price_modifiers {
            h.update((k.len() as u32).to_le_bytes());
            h.update(k.as_bytes());
            h.update(canonicalize_f64(m).to_bits().to_le_bytes());
        }

        let bytes = h.finalize();
        Sha256Digest {
            w0: u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
            w1: u64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            w2: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            w3: u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        }
    }
}

/// Canonical pre-order StructuredValue tree builder (sorts map keys in UTF-8 order).
enum VTree {
    Bool(bool),
    U32(u32),
    U64(u64),
    F64(f64),
    Str(String),
    Seq(Vec<VTree>),
    Map(Vec<(String, VTree)>),
}

impl VTree {
    fn map(entries: Vec<(&str, VTree)>) -> Self {
        let mut owned: Vec<(String, VTree)> = entries
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        owned.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        VTree::Map(owned)
    }

    fn into_structured_value(self) -> StructuredValue {
        let mut nodes = Vec::new();
        self.emit(&mut nodes);
        StructuredValue { nodes }
    }

    fn emit(self, out: &mut Vec<ValueNode>) -> u32 {
        let idx = out.len() as u32;
        out.push(ValueNode::Scalar(ScalarValue::NoneVal));
        match self {
            VTree::Bool(b) => out[idx as usize] = ValueNode::Scalar(ScalarValue::BoolVal(b)),
            VTree::U32(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::U32Val(v)),
            VTree::U64(v) => out[idx as usize] = ValueNode::Scalar(ScalarValue::U64Val(v)),
            VTree::F64(v) => {
                out[idx as usize] = ValueNode::Scalar(ScalarValue::F64Val(canonicalize_f64(v)))
            }
            VTree::Str(s) => out[idx as usize] = ValueNode::Scalar(ScalarValue::StrVal(s)),
            VTree::Seq(items) => {
                let mut children = Vec::with_capacity(items.len());
                for item in items {
                    children.push(item.emit(out));
                }
                out[idx as usize] = ValueNode::Sequence(children);
            }
            VTree::Map(mut entries) => {
                entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
                let mut fields = Vec::with_capacity(entries.len());
                for (k, v) in entries {
                    let child_idx = v.emit(out);
                    fields.push(FieldEntry {
                        key: k,
                        node_index: child_idx,
                    });
                }
                out[idx as usize] = ValueNode::Mapping(fields);
            }
        }
        idx
    }
}

/// Helper readers over StructuredValue arenas.
struct ArenaView<'a>(&'a StructuredValue);

impl<'a> ArenaView<'a> {
    fn get_field(&self, map_idx: u32, key: &str) -> Option<u32> {
        let node = self.0.nodes.get(map_idx as usize)?;
        if let ValueNode::Mapping(entries) = node {
            entries
                .binary_search_by(|e| e.key.as_bytes().cmp(key.as_bytes()))
                .ok()
                .map(|pos| entries[pos].node_index)
        } else {
            None
        }
    }

    fn str_at(&self, idx: u32) -> Option<&'a str> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::StrVal(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    fn u32_at(&self, idx: u32) -> Option<u32> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U32Val(v)) => Some(*v),
            ValueNode::Scalar(ScalarValue::S32Val(v)) if *v >= 0 => Some(*v as u32),
            ValueNode::Scalar(ScalarValue::U64Val(v)) => u32::try_from(*v).ok(),
            _ => None,
        }
    }

    fn u64_at(&self, idx: u32) -> Option<u64> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::U64Val(v)) => Some(*v),
            ValueNode::Scalar(ScalarValue::U32Val(v)) => Some(*v as u64),
            ValueNode::Scalar(ScalarValue::S64Val(v)) if *v >= 0 => Some(*v as u64),
            _ => None,
        }
    }

    fn f64_at(&self, idx: u32) -> Option<f64> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::F64Val(v)) => Some(canonicalize_f64(*v)),
            ValueNode::Scalar(ScalarValue::F32Val(v)) => Some(canonicalize_f64(*v as f64)),
            _ => None,
        }
    }

    fn bool_at(&self, idx: u32) -> Option<bool> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Scalar(ScalarValue::BoolVal(b)) => Some(*b),
            _ => None,
        }
    }

    fn seq_at(&self, idx: u32) -> Option<&'a [u32]> {
        match self.0.nodes.get(idx as usize)? {
            ValueNode::Sequence(items) => Some(items.as_slice()),
            _ => None,
        }
    }
}

fn empty_value() -> StructuredValue {
    StructuredValue { nodes: Vec::new() }
}

fn reject(code: &str, message: impl Into<String>) -> DomainRejection {
    DomainRejection {
        code: code.to_string(),
        message: message.into(),
        details: empty_value(),
    }
}

thread_local! {
    static STATE: RefCell<FarmSimulation> = RefCell::new(FarmSimulation::default());
}

struct TermFarmComponent;

impl Guest for TermFarmComponent {
    fn describe() -> ComponentDescriptor {
        ComponentDescriptor {
            game_id: "termfarm".to_string(),
            logic_version: Semver {
                major: 1,
                minor: 0,
                patch: 0,
            },
            state_schema_version: Semver {
                major: 1,
                minor: 0,
                patch: 0,
            },
        }
    }

    fn init_session(config: SessionInit) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = FarmSimulation::default();
            sim.session_id = config.session_id;
            sim.rng = DeterministicRng::from_seed(config.initial_seed);
            sim.current_tick = config.clock.tick;
            sim.market.last_rotation_tick = config.clock.tick;
            let sched = sim.compute_schedule(config.clock.tick);
            *cell.borrow_mut() = sim;
            Ok(sched)
        })
    }

    fn apply_static_data(
        clock: LogicalClock,
        pack: StaticDataPack,
    ) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.current_tick = clock.tick;
            let view = ArenaView(&pack.payload);

            match pack.namespace.as_str() {
                "termfarm.crops" => {
                    if pack.mode == DataLoadMode::ReplaceAll {
                        sim.crops.clear();
                    }

                    let Some(list_idx) = view.get_field(0, "crops").or(Some(0)) else {
                        return Err(LifecycleFailure {
                            code: "InvalidCropsPayload".to_string(),
                            message: "Missing crops sequence.".to_string(),
                        });
                    };

                    let Some(items) = view.seq_at(list_idx) else {
                        return Err(LifecycleFailure {
                            code: "InvalidCropsPayload".to_string(),
                            message: "Expected sequence of crop records.".to_string(),
                        });
                    };

                    for &item_idx in items {
                        let id = view
                            .get_field(item_idx, "id")
                            .and_then(|i| view.str_at(i))
                            .ok_or_else(|| LifecycleFailure {
                                code: "InvalidCropRecord".to_string(),
                                message: "Crop missing 'id'.".to_string(),
                            })?;
                        let icon = view
                            .get_field(item_idx, "icon")
                            .and_then(|i| view.str_at(i))
                            .unwrap_or("🌱");
                        let grow_time = view
                            .get_field(item_idx, "grow_time")
                            .and_then(|i| view.u64_at(i))
                            .ok_or_else(|| LifecycleFailure {
                                code: "InvalidCropRecord".to_string(),
                                message: format!("Crop '{id}' missing 'grow_time'."),
                            })?;
                        let base_buy_price = view
                            .get_field(item_idx, "base_buy_price")
                            .and_then(|i| view.u32_at(i))
                            .ok_or_else(|| LifecycleFailure {
                                code: "InvalidCropRecord".to_string(),
                                message: format!("Crop '{id}' missing 'base_buy_price'."),
                            })?;
                        let base_sell_price = view
                            .get_field(item_idx, "base_sell_price")
                            .and_then(|i| view.u32_at(i))
                            .ok_or_else(|| LifecycleFailure {
                                code: "InvalidCropRecord".to_string(),
                                message: format!("Crop '{id}' missing 'base_sell_price'."),
                            })?;

                        sim.crops.insert(
                            id.to_string(),
                            CropDef {
                                id: id.to_string(),
                                icon: icon.to_string(),
                                grow_time,
                                base_buy_price,
                                base_sell_price,
                            },
                        );
                    }

                    // Hydrate initial market if none exists yet or all current market seeds disappeared
                    let needs_market = sim.market.available_seeds.is_empty()
                        || sim
                            .market
                            .available_seeds
                            .iter()
                            .any(|s| !sim.crops.contains_key(s));
                    if needs_market {
                        sim.generate_market(clock.tick);
                    }
                }

                "termfarm.economy" => {
                    if pack.mode == DataLoadMode::ReplaceAll {
                        sim.economy = EconomyConfig::default();
                    }

                    if !pack.payload.nodes.is_empty() {
                        if let Some(v) = view
                            .get_field(0, "starting_coins")
                            .and_then(|i| view.u32_at(i))
                        {
                            sim.economy.starting_coins = v;
                        }
                        if let Some(v) = view
                            .get_field(0, "initial_plots")
                            .and_then(|i| view.u32_at(i))
                        {
                            sim.economy.initial_plots = v.max(1);
                        }
                        if let Some(v) = view
                            .get_field(0, "base_plot_price")
                            .and_then(|i| view.f64_at(i))
                        {
                            sim.economy.base_plot_price = v;
                        }
                        if let Some(v) = view
                            .get_field(0, "plot_price_growth")
                            .and_then(|i| view.f64_at(i))
                        {
                            sim.economy.plot_price_growth = v;
                        }
                        if let Some(v) = view
                            .get_field(0, "market_rotation_ticks")
                            .and_then(|i| view.u64_at(i))
                        {
                            sim.economy.market_rotation_ticks = v.max(1);
                        }
                        if let Some(v) = view
                            .get_field(0, "market_max_items")
                            .and_then(|i| view.u32_at(i))
                        {
                            sim.economy.market_max_items = v.max(1);
                        }
                        if let Some(v) = view
                            .get_field(0, "manual_rotate_cost")
                            .and_then(|i| view.u32_at(i))
                        {
                            sim.economy.manual_rotate_cost = v;
                        }
                        if let Some(v) = view
                            .get_field(0, "min_modifier")
                            .and_then(|i| view.f64_at(i))
                        {
                            sim.economy.min_modifier = v;
                        }
                        if let Some(v) = view
                            .get_field(0, "max_modifier")
                            .and_then(|i| view.f64_at(i))
                        {
                            sim.economy.max_modifier = v;
                        }
                    }

                    // Apply genesis coins/plots once at session bootstrap before gameplay
                    if !sim.economy_applied_to_genesis && clock.tick == 0 {
                        sim.coins = sim.economy.starting_coins;
                        sim.plots = (0..sim.economy.initial_plots)
                            .map(|_| PlotState::default())
                            .collect();
                        sim.economy_applied_to_genesis = true;
                    }
                }

                other => {
                    return Err(LifecycleFailure {
                        code: "UnknownStaticDataNamespace".to_string(),
                        message: format!("Unrecognized static data namespace '{other}'."),
                    });
                }
            }

            Ok(sim.compute_schedule(clock.tick))
        })
    }

    fn remove_static_data(
        clock: LogicalClock,
        namespace: String,
    ) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.current_tick = clock.tick;
            match namespace.as_str() {
                "termfarm.crops" => sim.crops.clear(),
                "termfarm.economy" => sim.economy = EconomyConfig::default(),
                _ => {}
            }
            Ok(sim.compute_schedule(clock.tick))
        })
    }

    fn step_next_event(tick: u64) -> Result<TickOutcome, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.current_tick = tick;
            let mut events = Vec::new();

            // 1. Check crop maturations due at `<= tick`
            for idx in 0..sim.plots.len() {
                let matured_info = if let Some(ref mut planted) = sim.plots[idx].planted {
                    if !planted.matured_notified && tick >= planted.ready_at {
                        planted.matured_notified = true;
                        Some(planted.crop_id.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some(crop_id) = matured_info {
                    let icon = sim
                        .crops
                        .get(&crop_id)
                        .map(|c| c.icon.clone())
                        .unwrap_or_else(|| "🌾".to_string());
                    events.push(DomainEvent {
                        event_kind: "crop.matured".to_string(),
                        payload: VTree::map(vec![
                            ("crop_id", VTree::Str(crop_id)),
                            ("icon", VTree::Str(icon)),
                            ("plot_index", VTree::U32(idx as u32)),
                        ])
                        .into_structured_value(),
                    });
                }
            }

            // 2. Check 4-hour market rotation due at `<= tick`
            if !sim.crops.is_empty() && sim.economy.market_rotation_ticks > 0 {
                let next_rot = sim
                    .market
                    .last_rotation_tick
                    .saturating_add(sim.economy.market_rotation_ticks);
                if tick >= next_rot {
                    sim.generate_market(tick);
                    let seeds_seq = sim
                        .market
                        .available_seeds
                        .iter()
                        .map(|s| VTree::Str(s.clone()))
                        .collect();
                    events.push(DomainEvent {
                        event_kind: "market.rotated".to_string(),
                        payload: VTree::map(vec![
                            ("available_seeds", VTree::Seq(seeds_seq)),
                            ("tick", VTree::U64(tick)),
                        ])
                        .into_structured_value(),
                    });
                }
            }

            let schedule = sim.compute_schedule(tick);
            Ok(TickOutcome { events, schedule })
        })
    }

    fn apply_command(cmd: DomainCommand) -> Result<CommandOutcome, DomainRejection> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            let now = cmd.clock.tick;
            let view = ArenaView(&cmd.payload);
            let mut events = Vec::new();

            match cmd.command_kind.as_str() {
                "farm.inspect" => {
                    sim.current_tick = now;
                }

                "market.buy" => {
                    if cmd.payload.nodes.is_empty() {
                        return Err(reject("InvalidPayload", "Missing market.buy payload."));
                    }
                    let seed_id = view
                        .get_field(0, "seed_id")
                        .and_then(|i| view.str_at(i))
                        .ok_or_else(|| reject("MissingSeedId", "Missing 'seed_id' field."))?;
                    let amount = view
                        .get_field(0, "amount")
                        .and_then(|i| view.u32_at(i))
                        .unwrap_or(1);

                    if amount == 0 {
                        return Err(reject("InvalidAmount", "Amount must be greater than 0."));
                    }
                    if !sim.crops.contains_key(seed_id) {
                        return Err(reject("UnknownSeed", format!("Unknown seed: {seed_id}")));
                    }
                    if !sim.market.available_seeds.iter().any(|s| s == seed_id) {
                        return Err(reject(
                            "SeedNotAvailable",
                            format!("Seed '{seed_id}' is not in the current market rotation."),
                        ));
                    }

                    let unit_price = sim.buy_price(seed_id).unwrap_or(0);
                    let total_price = unit_price
                        .checked_mul(amount)
                        .ok_or_else(|| reject("PriceOverflow", "Purchase total overflowed."))?;

                    if sim.coins < total_price {
                        return Err(reject(
                            "InsufficientCoins",
                            format!(
                                "Not enough coins: need {total_price}, have {}.",
                                sim.coins
                            ),
                        ));
                    }

                    sim.coins -= total_price;
                    *sim.seed_inventory.entry(seed_id.to_string()).or_insert(0) += amount;
                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;

                    let icon = sim.crops[seed_id].icon.clone();
                    events.push(DomainEvent {
                        event_kind: "seed.bought".to_string(),
                        payload: VTree::map(vec![
                            ("amount", VTree::U32(amount)),
                            ("icon", VTree::Str(icon)),
                            ("seed_id", VTree::Str(seed_id.to_string())),
                            ("total_price", VTree::U32(total_price)),
                            ("unit_price", VTree::U32(unit_price)),
                        ])
                        .into_structured_value(),
                    });
                }

                "market.rotate" => {
                    let cost = sim.economy.manual_rotate_cost;
                    if sim.coins < cost {
                        return Err(reject(
                            "InsufficientCoins",
                            format!("Need {cost} coins to rotate the market, have {}.", sim.coins),
                        ));
                    }

                    sim.coins -= cost;
                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;
                    sim.generate_market(now);

                    let seeds_seq = sim
                        .market
                        .available_seeds
                        .iter()
                        .map(|s| VTree::Str(s.clone()))
                        .collect();
                    events.push(DomainEvent {
                        event_kind: "market.rotated".to_string(),
                        payload: VTree::map(vec![
                            ("available_seeds", VTree::Seq(seeds_seq)),
                            ("paid_coins", VTree::U32(cost)),
                            ("tick", VTree::U64(now)),
                        ])
                        .into_structured_value(),
                    });
                }

                "farm.plant" => {
                    if cmd.payload.nodes.is_empty() {
                        return Err(reject("InvalidPayload", "Missing farm.plant payload."));
                    }
                    let seed_id = view
                        .get_field(0, "seed_id")
                        .and_then(|i| view.str_at(i))
                        .ok_or_else(|| reject("MissingSeedId", "Missing 'seed_id' field."))?;
                    let requested_plot = view
                        .get_field(0, "plot_index")
                        .and_then(|i| view.u32_at(i));

                    let Some(crop) = sim.crops.get(seed_id).cloned() else {
                        return Err(reject("UnknownSeed", format!("Unknown seed: {seed_id}")));
                    };

                    let owned = sim.seed_inventory.get(seed_id).copied().unwrap_or(0);
                    if owned == 0 {
                        return Err(reject(
                            "NoSeedsOwned",
                            format!("You don't have any {seed_id} seeds."),
                        ));
                    }

                    let plot_idx = match requested_plot {
                        Some(idx) => {
                            let i = idx as usize;
                            if i >= sim.plots.len() {
                                return Err(reject("InvalidPlotIndex", "Plot index out of range."));
                            }
                            if sim.plots[i].planted.is_some() {
                                return Err(reject("PlotOccupied", "Selected plot is already occupied."));
                            }
                            i
                        }
                        None => sim
                            .plots
                            .iter()
                            .position(|p| p.planted.is_none())
                            .ok_or_else(|| {
                                reject(
                                    "NoAvailablePlots",
                                    "No available plots. Harvest crops or purchase a new plot.",
                                )
                            })?,
                    };

                    let ready_at = now.saturating_add(crop.grow_time);
                    sim.plots[plot_idx].planted = Some(PlantedCrop {
                        crop_id: seed_id.to_string(),
                        planted_at: now,
                        ready_at,
                        matured_notified: crop.grow_time == 0,
                    });

                    if owned == 1 {
                        sim.seed_inventory.remove(seed_id);
                    } else {
                        sim.seed_inventory.insert(seed_id.to_string(), owned - 1);
                    }
                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;

                    events.push(DomainEvent {
                        event_kind: "crop.planted".to_string(),
                        payload: VTree::map(vec![
                            ("icon", VTree::Str(crop.icon)),
                            ("plot_index", VTree::U32(plot_idx as u32)),
                            ("ready_at", VTree::U64(ready_at)),
                            ("seed_id", VTree::Str(seed_id.to_string())),
                        ])
                        .into_structured_value(),
                    });
                }

                "farm.harvest" => {
                    let requested_plot = if !cmd.payload.nodes.is_empty() {
                        view.get_field(0, "plot_index").and_then(|i| view.u32_at(i))
                    } else {
                        None
                    };

                    let mut harvested_counts: BTreeMap<String, u32> = BTreeMap::new();

                    match requested_plot {
                        Some(idx) => {
                            let i = idx as usize;
                            if i >= sim.plots.len() {
                                return Err(reject("InvalidPlotIndex", "Plot index out of range."));
                            }
                            let Some(ref p) = sim.plots[i].planted else {
                                return Err(reject("PlotEmpty", "Plot has no planted crop."));
                            };
                            if now < p.ready_at {
                                return Err(reject("CropNotReady", "Crop is still growing."));
                            }
                            let cid = p.crop_id.clone();
                            sim.plots[i].planted = None;
                            *sim.crop_inventory.entry(cid.clone()).or_insert(0) += 1;
                            *harvested_counts.entry(cid).or_insert(0) += 1;
                        }
                        None => {
                            let sim_ref = &mut *sim;
                            for plot in &mut sim_ref.plots {
                                let ready_crop = match &plot.planted {
                                    Some(p) if now >= p.ready_at => Some(p.crop_id.clone()),
                                    _ => None,
                                };
                                if let Some(cid) = ready_crop {
                                    plot.planted = None;
                                    *sim_ref.crop_inventory.entry(cid.clone()).or_insert(0) += 1;
                                    *harvested_counts.entry(cid).or_insert(0) += 1;
                                }
                            }
                        }
                    }

                    if harvested_counts.is_empty() {
                        return Err(reject("NothingToHarvest", "No mature crops ready to harvest."));
                    }

                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;

                    for (cid, qty) in harvested_counts {
                        let icon = sim
                            .crops
                            .get(&cid)
                            .map(|c| c.icon.clone())
                            .unwrap_or_else(|| "🌾".to_string());
                        events.push(DomainEvent {
                            event_kind: "crop.harvested".to_string(),
                            payload: VTree::map(vec![
                                ("amount", VTree::U32(qty)),
                                ("crop_id", VTree::Str(cid)),
                                ("icon", VTree::Str(icon)),
                            ])
                            .into_structured_value(),
                        });
                    }
                }

                "inventory.sell" => {
                    let target_crop = if !cmd.payload.nodes.is_empty() {
                        view.get_field(0, "crop_id").and_then(|i| view.str_at(i))
                    } else {
                        None
                    };
                    let requested_amount = if !cmd.payload.nodes.is_empty() {
                        view.get_field(0, "amount")
                            .and_then(|i| view.u32_at(i))
                            .unwrap_or(0)
                    } else {
                        0
                    };

                    if let Some(cid) = target_crop {
                        let owned = sim.crop_inventory.get(cid).copied().unwrap_or(0);
                        if owned == 0 {
                            return Err(reject("NoCropsToSell", format!("You have no '{cid}' to sell.")));
                        }
                        let sell_qty = if requested_amount == 0 {
                            owned
                        } else {
                            requested_amount
                        };
                        if sell_qty > owned {
                            return Err(reject(
                                "InsufficientCrops",
                                format!("Cannot sell {sell_qty}x {cid}; only own {owned}."),
                            ));
                        }

                        let unit = sim.sell_price(cid).unwrap_or(1);
                        let earned = unit.saturating_mul(sell_qty);
                        sim.coins = sim.coins.saturating_add(earned);
                        if sell_qty == owned {
                            sim.crop_inventory.remove(cid);
                        } else {
                            sim.crop_inventory.insert(cid.to_string(), owned - sell_qty);
                        }

                        events.push(DomainEvent {
                            event_kind: "crop.sold".to_string(),
                            payload: VTree::map(vec![
                                ("amount", VTree::U32(sell_qty)),
                                ("crop_id", VTree::Str(cid.to_string())),
                                ("total_coins", VTree::U32(earned)),
                                ("unit_price", VTree::U32(unit)),
                            ])
                            .into_structured_value(),
                        });
                    } else {
                        // Sell all harvested crops (matching termfarm TUI `<s>` keybind!)
                        if sim.crop_inventory.is_empty() {
                            return Err(reject("NoCropsToSell", "You don't have any crops to sell."));
                        }
                        let all_owned: Vec<(String, u32)> = sim
                            .crop_inventory
                            .iter()
                            .map(|(k, &v)| (k.clone(), v))
                            .collect();
                        sim.crop_inventory.clear();

                        for (cid, qty) in all_owned {
                            let unit = sim.sell_price(&cid).unwrap_or(1);
                            let earned = unit.saturating_mul(qty);
                            sim.coins = sim.coins.saturating_add(earned);
                            events.push(DomainEvent {
                                event_kind: "crop.sold".to_string(),
                                payload: VTree::map(vec![
                                    ("amount", VTree::U32(qty)),
                                    ("crop_id", VTree::Str(cid)),
                                    ("total_coins", VTree::U32(earned)),
                                    ("unit_price", VTree::U32(unit)),
                                ])
                                .into_structured_value(),
                            });
                        }
                    }

                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;
                }

                "farm.buy-plot" => {
                    let price = sim.next_plot_price();
                    if sim.coins < price {
                        return Err(reject(
                            "InsufficientCoins",
                            format!("Need {price} coins for plot #{}, have {}.", sim.plots.len() + 1, sim.coins),
                        ));
                    }

                    sim.coins -= price;
                    sim.plots.push(PlotState::default());
                    sim.current_tick = now;
                    sim.economy_applied_to_genesis = true;

                    events.push(DomainEvent {
                        event_kind: "plot.purchased".to_string(),
                        payload: VTree::map(vec![
                            ("paid_coins", VTree::U32(price)),
                            ("total_plots", VTree::U32(sim.plots.len() as u32)),
                        ])
                        .into_structured_value(),
                    });
                }

                other => {
                    return Err(reject("UnknownCommand", format!("Unknown command '{other}'.")));
                }
            }

            let response = sim.build_farm_view(now);
            let schedule = sim.compute_schedule(now);
            Ok(CommandOutcome {
                response,
                events,
                schedule,
            })
        })
    }

    fn compute_state_hash() -> Sha256Digest {
        STATE.with(|cell| cell.borrow().compute_sha256())
    }

    fn export_state(tick: u64) -> Result<StateSnapshot, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.current_tick = tick;

            let plots_seq = sim
                .plots
                .iter()
                .map(|p| match &p.planted {
                    Some(pl) => VTree::map(vec![
                        ("crop_id", VTree::Str(pl.crop_id.clone())),
                        ("has_crop", VTree::Bool(true)),
                        ("matured_notified", VTree::Bool(pl.matured_notified)),
                        ("planted_at", VTree::U64(pl.planted_at)),
                        ("ready_at", VTree::U64(pl.ready_at)),
                    ]),
                    None => VTree::map(vec![("has_crop", VTree::Bool(false))]),
                })
                .collect();

            let seeds_seq = sim
                .seed_inventory
                .iter()
                .map(|(k, &v)| VTree::map(vec![("amount", VTree::U32(v)), ("id", VTree::Str(k.clone()))]))
                .collect();

            let crops_seq = sim
                .crop_inventory
                .iter()
                .map(|(k, &v)| VTree::map(vec![("amount", VTree::U32(v)), ("id", VTree::Str(k.clone()))]))
                .collect();

            let avail_seq = sim
                .market
                .available_seeds
                .iter()
                .map(|s| VTree::Str(s.clone()))
                .collect();

            let mods_seq = sim
                .market
                .price_modifiers
                .iter()
                .map(|(k, &m)| {
                    VTree::map(vec![
                        ("id", VTree::Str(k.clone())),
                        ("modifier", VTree::F64(canonicalize_f64(m))),
                    ])
                })
                .collect();

            let structured_state = VTree::map(vec![
                ("available_seeds", VTree::Seq(avail_seq)),
                ("coins", VTree::U32(sim.coins)),
                ("crop_inventory", VTree::Seq(crops_seq)),
                ("economy_applied", VTree::Bool(sim.economy_applied_to_genesis)),
                ("last_rotation_tick", VTree::U64(sim.market.last_rotation_tick)),
                ("plots", VTree::Seq(plots_seq)),
                ("price_modifiers", VTree::Seq(mods_seq)),
                (
                    "rng",
                    VTree::Seq(vec![
                        VTree::U64(sim.rng.s[0]),
                        VTree::U64(sim.rng.s[1]),
                        VTree::U64(sim.rng.s[2]),
                        VTree::U64(sim.rng.s[3]),
                    ]),
                ),
                ("seed_inventory", VTree::Seq(seeds_seq)),
                ("session_id", VTree::Str(sim.session_id.clone())),
            ])
            .into_structured_value();

            let schedule = sim.compute_schedule(tick);
            let state_digest = sim.compute_sha256();

            Ok(StateSnapshot {
                schema_version: Semver {
                    major: 1,
                    minor: 0,
                    patch: 0,
                },
                tick,
                schedule,
                state_digest,
                structured_state,
                auxiliary_blob: Vec::new(),
            })
        })
    }

    fn import_state(snapshot: StateSnapshot) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            restore_into(&mut sim, snapshot.tick, &snapshot.structured_state)?;
            Ok(sim.compute_schedule(snapshot.tick))
        })
    }

    fn migrate_state(
        clock: LogicalClock,
        _from_logic_version: Semver,
        prior_state: StateSnapshot,
        _migration_params: StructuredValue,
    ) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            restore_into(&mut sim, clock.tick, &prior_state.structured_state)?;
            Ok(sim.compute_schedule(clock.tick))
        })
    }
}

fn restore_into(
    sim: &mut FarmSimulation,
    tick: u64,
    state: &StructuredValue,
) -> Result<(), LifecycleFailure> {
    let view = ArenaView(state);
    if state.nodes.is_empty() {
        return Err(LifecycleFailure {
            code: "EmptySnapshotState".to_string(),
            message: "Cannot restore empty structured state.".to_string(),
        });
    }

    sim.current_tick = tick;
    sim.session_id = view
        .get_field(0, "session_id")
        .and_then(|i| view.str_at(i))
        .unwrap_or("")
        .to_string();
    sim.coins = view
        .get_field(0, "coins")
        .and_then(|i| view.u32_at(i))
        .unwrap_or(0);
    sim.economy_applied_to_genesis = view
        .get_field(0, "economy_applied")
        .and_then(|i| view.bool_at(i))
        .unwrap_or(true);

    if let Some(rng_seq) = view.get_field(0, "rng").and_then(|i| view.seq_at(i)) {
        if rng_seq.len() == 4 {
            for k in 0..4 {
                sim.rng.s[k] = view.u64_at(rng_seq[k]).unwrap_or(0);
            }
        }
    }

    sim.plots.clear();
    if let Some(plots_seq) = view.get_field(0, "plots").and_then(|i| view.seq_at(i)) {
        for &p_idx in plots_seq {
            let has_crop = view
                .get_field(p_idx, "has_crop")
                .and_then(|i| view.bool_at(i))
                .unwrap_or(false);
            if has_crop {
                let cid = view
                    .get_field(p_idx, "crop_id")
                    .and_then(|i| view.str_at(i))
                    .unwrap_or("")
                    .to_string();
                let planted_at = view
                    .get_field(p_idx, "planted_at")
                    .and_then(|i| view.u64_at(i))
                    .unwrap_or(0);
                let ready_at = view
                    .get_field(p_idx, "ready_at")
                    .and_then(|i| view.u64_at(i))
                    .unwrap_or(0);
                let matured_notified = view
                    .get_field(p_idx, "matured_notified")
                    .and_then(|i| view.bool_at(i))
                    .unwrap_or(false);
                sim.plots.push(PlotState {
                    planted: Some(PlantedCrop {
                        crop_id: cid,
                        planted_at,
                        ready_at,
                        matured_notified,
                    }),
                });
            } else {
                sim.plots.push(PlotState::default());
            }
        }
    }

    sim.seed_inventory.clear();
    if let Some(seeds_seq) = view
        .get_field(0, "seed_inventory")
        .and_then(|i| view.seq_at(i))
    {
        for &s_idx in seeds_seq {
            if let (Some(id), Some(amt)) = (
                view.get_field(s_idx, "id").and_then(|i| view.str_at(i)),
                view.get_field(s_idx, "amount").and_then(|i| view.u32_at(i)),
            ) {
                sim.seed_inventory.insert(id.to_string(), amt);
            }
        }
    }

    sim.crop_inventory.clear();
    if let Some(crops_seq) = view
        .get_field(0, "crop_inventory")
        .and_then(|i| view.seq_at(i))
    {
        for &c_idx in crops_seq {
            if let (Some(id), Some(amt)) = (
                view.get_field(c_idx, "id").and_then(|i| view.str_at(i)),
                view.get_field(c_idx, "amount").and_then(|i| view.u32_at(i)),
            ) {
                sim.crop_inventory.insert(id.to_string(), amt);
            }
        }
    }

    sim.market.last_rotation_tick = view
        .get_field(0, "last_rotation_tick")
        .and_then(|i| view.u64_at(i))
        .unwrap_or(0);
    sim.market.available_seeds.clear();
    if let Some(avail_seq) = view
        .get_field(0, "available_seeds")
        .and_then(|i| view.seq_at(i))
    {
        for &a_idx in avail_seq {
            if let Some(s) = view.str_at(a_idx) {
                sim.market.available_seeds.push(s.to_string());
            }
        }
    }

    sim.market.price_modifiers.clear();
    if let Some(mods_seq) = view
        .get_field(0, "price_modifiers")
        .and_then(|i| view.seq_at(i))
    {
        for &m_idx in mods_seq {
            if let (Some(id), Some(mod_val)) = (
                view.get_field(m_idx, "id").and_then(|i| view.str_at(i)),
                view.get_field(m_idx, "modifier")
                    .and_then(|i| view.f64_at(i)),
            ) {
                sim.market.price_modifiers.insert(id.to_string(), mod_val);
            }
        }
    }

    Ok(())
}

export!(TermFarmComponent);
