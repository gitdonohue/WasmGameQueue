#[path = "model.generated.rs"]
pub mod model;

use model::{CropCatalog, CropDef, EconomyConfig};
use wasm_game_queue_protocol::StructuredValue;
use wasm_game_queue_packager::{DataLoadMode, DataPack, encode_value};

pub const GAME_ID: &str = "termfarm";
pub const CROPS_NAMESPACE: &str = "termfarm.crops";
pub const ECONOMY_NAMESPACE: &str = "termfarm.economy";

fn crop(id: &str, icon: &str, grow_time: u64, base_buy_price: u32, base_sell_price: u32) -> CropDef {
    CropDef {
        id: id.to_string(),
        icon: Some(icon.to_string()),
        grow_time,
        base_buy_price,
        base_sell_price,
    }
}

/// Exact 13 crops from `indium114/termfarm/src/crops.rs`.
pub fn base_crops() -> Vec<CropDef> {
    vec![
        crop("wheat",      "🌾", 60 * 5,  5,  8),
        crop("carrot",     "🥕", 60 * 8,  8,  13),
        crop("corn",       "🌽", 60 * 7,  9,  11),
        crop("potato",     "🥔", 60 * 9,  3,  4),
        crop("tomato",     "🍅", 60 * 7,  11, 15),
        crop("strawberry", "🍓", 60 * 12, 20, 30),
        crop("grape",      "🍇", 60 * 15, 23, 25),
        crop("watermelon", "🍉", 60 * 20, 30, 35),
        crop("broccoli",   "🥦", 60 * 8,  4,  7),
        crop("avocado",    "🥑", 60 * 5,  6,  9),
        crop("mango",      "🥭", 60 * 15, 14, 20),
        crop("cantaloupe", "🍈", 60 * 20, 15, 25),
        crop("lemon",      "🍋", 60 * 8,  10, 12),
    ]
}

/// Exact default economy parameters from `indium114/termfarm` (`init_cmd.rs`, `market.rs`, `plot_pricing.rs`).
pub fn base_economy() -> EconomyConfig {
    EconomyConfig {
        starting_coins: Some(150),
        initial_plots: Some(3),
        base_plot_price: Some(100.0),
        plot_price_growth: Some(1.5),
        market_rotation_ticks: Some(4 * 60 * 60), // 14,400 ticks (4 hours at 1 tick/sec)
        market_max_items: Some(3),
        manual_rotate_cost: Some(350),
        min_modifier: Some(0.7),
        max_modifier: Some(1.3),
    }
}

/// Live-ops seasonal overlay pack (`DataLoadMode.Overlay`) demonstrating GaaS balance updates
/// authored in Rust data packs and delivered in-band without recompiling the WASM component.
pub fn harvest_festival_overlay_crops() -> Vec<CropDef> {
    vec![
        crop("pumpkin",    "🎃", 60 * 6,  12, 28),
        crop("strawberry", "🍓", 60 * 10, 20, 42),
        crop("watermelon", "🍉", 60 * 15, 30, 52),
        crop("cantaloupe", "🍈", 60 * 15, 15, 38),
    ]
}

fn catalog(crops: Vec<CropDef>) -> StructuredValue {
    CropCatalog { crops }.to_structured_value()
}

/// Returns the ordered bootstrap static data packs loaded at session genesis.
pub fn build_bootstrap_packs() -> Vec<DataPack> {
    let (econ_bytes, econ_sha) = encode_value(&base_economy().to_structured_value());
    let (crops_bytes, crops_sha) = encode_value(&catalog(base_crops()));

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
    let (fest_bytes, fest_sha) = encode_value(&catalog(harvest_festival_overlay_crops()));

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
        let crops = base_crops();
        assert_eq!(crops.len(), 13);
        let ids: BTreeSet<&str> = crops.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids.len(), 13);
        for crop in &crops {
            assert!(crop.grow_time > 0);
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
