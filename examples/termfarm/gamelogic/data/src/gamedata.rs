use wasm_game_queue_packager::{DataLoadMode, DataPack, encode_payload};
use wasm_game_queue_protocol::ValueTree;

pub const GAME_ID: &str = "termfarm";
pub const CROPS_NAMESPACE: &str = "termfarm.crops";
pub const ECONOMY_NAMESPACE: &str = "termfarm.economy";

#[derive(Clone, Copy, Debug)]
pub struct CropDefinition {
    pub id: &'static str,
    pub icon: &'static str,
    pub grow_time_seconds: u64,
    pub base_buy_price: u32,
    pub base_sell_price: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct EconomyDefinition {
    pub starting_coins: u32,
    pub initial_plots: u32,
    pub base_plot_price: f64,
    pub plot_price_growth: f64,
    pub market_rotation_ticks: u64,
    pub market_max_items: u32,
    pub manual_rotate_cost: u32,
    pub min_modifier: f64,
    pub max_modifier: f64,
}

/// Exact 13 crops from `indium114/termfarm/src/crops.rs`.
pub const BASE_CROPS: &[CropDefinition] = &[
    CropDefinition { id: "wheat",      icon: "🌾", grow_time_seconds: 60 * 5,  base_buy_price: 5,  base_sell_price: 8  },
    CropDefinition { id: "carrot",     icon: "🥕", grow_time_seconds: 60 * 8,  base_buy_price: 8,  base_sell_price: 13 },
    CropDefinition { id: "corn",       icon: "🌽", grow_time_seconds: 60 * 7,  base_buy_price: 9,  base_sell_price: 11 },
    CropDefinition { id: "potato",     icon: "🥔", grow_time_seconds: 60 * 9,  base_buy_price: 3,  base_sell_price: 4  },
    CropDefinition { id: "tomato",     icon: "🍅", grow_time_seconds: 60 * 7,  base_buy_price: 11, base_sell_price: 15 },
    CropDefinition { id: "strawberry", icon: "🍓", grow_time_seconds: 60 * 12, base_buy_price: 20, base_sell_price: 30 },
    CropDefinition { id: "grape",      icon: "🍇", grow_time_seconds: 60 * 15, base_buy_price: 23, base_sell_price: 25 },
    CropDefinition { id: "watermelon", icon: "🍉", grow_time_seconds: 60 * 20, base_buy_price: 30, base_sell_price: 35 },
    CropDefinition { id: "broccoli",   icon: "🥦", grow_time_seconds: 60 * 8,  base_buy_price: 4,  base_sell_price: 7  },
    CropDefinition { id: "avocado",    icon: "🥑", grow_time_seconds: 60 * 5,  base_buy_price: 6,  base_sell_price: 9  },
    CropDefinition { id: "mango",      icon: "🥭", grow_time_seconds: 60 * 15, base_buy_price: 14, base_sell_price: 20 },
    CropDefinition { id: "cantaloupe", icon: "🍈", grow_time_seconds: 60 * 20, base_buy_price: 15, base_sell_price: 25 },
    CropDefinition { id: "lemon",      icon: "🍋", grow_time_seconds: 60 * 8,  base_buy_price: 10, base_sell_price: 12 },
];

/// Exact default economy parameters from `indium114/termfarm` (`init_cmd.rs`, `market.rs`, `plot_pricing.rs`).
pub const BASE_ECONOMY: EconomyDefinition = EconomyDefinition {
    starting_coins: 150,
    initial_plots: 3,
    base_plot_price: 100.0,
    plot_price_growth: 1.5,
    market_rotation_ticks: 4 * 60 * 60, // 14,400 ticks (4 hours at 1 tick/sec)
    market_max_items: 3,
    manual_rotate_cost: 350,
    min_modifier: 0.7,
    max_modifier: 1.3,
};

/// Live-ops seasonal overlay pack (`DataLoadMode.Overlay`) demonstrating GaaS balance updates
/// authored in Rust data packs and delivered in-band without recompiling the WASM component.
pub const HARVEST_FESTIVAL_OVERLAY_CROPS: &[CropDefinition] = &[
    CropDefinition { id: "pumpkin",    icon: "🎃", grow_time_seconds: 60 * 6,  base_buy_price: 12, base_sell_price: 28 },
    CropDefinition { id: "strawberry", icon: "🍓", grow_time_seconds: 60 * 10, base_buy_price: 20, base_sell_price: 42 },
    CropDefinition { id: "watermelon", icon: "🍉", grow_time_seconds: 60 * 15, base_buy_price: 30, base_sell_price: 52 },
    CropDefinition { id: "cantaloupe", icon: "🍈", grow_time_seconds: 60 * 15, base_buy_price: 15, base_sell_price: 38 },
];

pub fn build_crops_tree(crops: &[CropDefinition]) -> ValueTree {
    let items: Vec<ValueTree> = crops
        .iter()
        .map(|c| {
            ValueTree::map(vec![
                ("base_buy_price", ValueTree::u32(c.base_buy_price)),
                ("base_sell_price", ValueTree::u32(c.base_sell_price)),
                ("grow_time", ValueTree::u64(c.grow_time_seconds)),
                ("icon", ValueTree::str(c.icon)),
                ("id", ValueTree::str(c.id)),
            ])
        })
        .collect();

    ValueTree::map(vec![("crops", ValueTree::seq(items))])
}

pub fn build_economy_tree(econ: &EconomyDefinition) -> ValueTree {
    ValueTree::map(vec![
        ("base_plot_price", ValueTree::f64(econ.base_plot_price)),
        ("initial_plots", ValueTree::u32(econ.initial_plots)),
        ("manual_rotate_cost", ValueTree::u32(econ.manual_rotate_cost)),
        ("market_max_items", ValueTree::u32(econ.market_max_items)),
        ("market_rotation_ticks", ValueTree::u64(econ.market_rotation_ticks)),
        ("max_modifier", ValueTree::f64(econ.max_modifier)),
        ("min_modifier", ValueTree::f64(econ.min_modifier)),
        ("plot_price_growth", ValueTree::f64(econ.plot_price_growth)),
        ("starting_coins", ValueTree::u32(econ.starting_coins)),
    ])
}

/// Returns the ordered bootstrap static data packs loaded at session genesis.
pub fn build_bootstrap_packs() -> Vec<DataPack> {
    let (econ_bytes, econ_sha) = encode_payload(build_economy_tree(&BASE_ECONOMY));
    let (crops_bytes, crops_sha) = encode_payload(build_crops_tree(BASE_CROPS));

    vec![
        DataPack {
            id: "economy-base",
            title: "Base Economy",
            icon: "🪙",
            applied_message: "Base economy parameters loaded.",
            namespace: ECONOMY_NAMESPACE,
            schema_version: (1, 0, 0),
            mode: DataLoadMode::ReplaceAll,
            relative_file: "data/termfarm.economy.v1.0.0.wgqv",
            payload_bytes: econ_bytes,
            sha256_hex: econ_sha,
        },
        DataPack {
            id: "crops-base",
            title: "Base Crops Catalog",
            icon: "🌾",
            applied_message: "Base crops catalog loaded.",
            namespace: CROPS_NAMESPACE,
            schema_version: (1, 0, 0),
            mode: DataLoadMode::ReplaceAll,
            relative_file: "data/termfarm.crops.v1.0.0.wgqv",
            payload_bytes: crops_bytes,
            sha256_hex: crops_sha,
        },
    ]
}

/// Returns optional live-ops overlay static data packs available mid-session.
pub fn build_live_ops_overlays() -> Vec<DataPack> {
    let (fest_bytes, fest_sha) = encode_payload(build_crops_tree(HARVEST_FESTIVAL_OVERLAY_CROPS));

    vec![DataPack {
        id: "harvest-festival",
        title: "Harvest Festival",
        icon: "🎃",
        applied_message: "Live-Ops Static Data Overlay applied: 🎃 Pumpkin added & berry/melon sell prices boosted!",
        namespace: CROPS_NAMESPACE,
        schema_version: (1, 1, 0),
        mode: DataLoadMode::Overlay,
        relative_file: "data/termfarm.crops.harvest_festival.v1.1.0.wgqv",
        payload_bytes: fest_bytes,
        sha256_hex: fest_sha,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn base_crops_match_termfarm_count_and_unique_ids() {
        assert_eq!(BASE_CROPS.len(), 13);
        let ids: BTreeSet<&str> = BASE_CROPS.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), 13);
        for crop in BASE_CROPS {
            assert!(crop.grow_time_seconds > 0);
            assert!(crop.base_sell_price > crop.base_buy_price);
        }
    }

    #[test]
    fn pack_encoding_is_deterministic_and_non_empty() {
        let p1 = build_bootstrap_packs();
        let p2 = build_bootstrap_packs();
        assert_eq!(p1.len(), 2);
        for (a, b) in p1.iter().zip(p2.iter()) {
            assert!(!a.payload_bytes.is_empty());
            assert_eq!(a.payload_bytes, b.payload_bytes);
            assert_eq!(a.sha256_hex, b.sha256_hex);
            assert_eq!(a.sha256_hex.len(), 64);
        }

        let overlays = build_live_ops_overlays();
        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].id, "harvest-festival");
        assert_eq!(overlays[0].sha256_hex.len(), 64);
    }
}
