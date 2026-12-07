// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Authoritative BosWars balance. Every value enters the component as a canonical `WGQ-VAL`
//! static data pack loaded by the queue, including the live-ops overlays.

use boswars_model::{
    BalanceConfig, BuildingCatalog, BuildingDef, UnitCatalog, UnitDef,
};
use wasm_game_queue_packager::{DataLoadMode, DataPack, encode_value};
use wasm_game_queue_protocol::StructuredValue;

pub const GAME_ID: &str = "boswars";
pub const UNITS_NAMESPACE: &str = "boswars.units";
pub const BUILDINGS_NAMESPACE: &str = "boswars.buildings";
pub const BALANCE_NAMESPACE: &str = "boswars.balance";

fn unit(
    id: &str,
    name: &str,
    icon: &str,
    description: &str,
    hp: u32,
    speed: u32,
    damage: u32,
    range: u32,
    cooldown: u32,
    sight: u32,
    gold: u32,
    oil: u32,
    supply: u32,
    train: u32,
    cargo: u32,
    can_harvest: bool,
    can_build: bool,
    can_attack: bool,
) -> UnitDef {
    UnitDef {
        id: id.to_string(),
        name: name.to_string(),
        icon: icon.to_string(),
        description: description.to_string(),
        hp,
        speed,
        damage,
        range,
        cooldown_ticks: cooldown,
        sight,
        cost_gold: gold,
        cost_oil: oil,
        supply,
        train_ticks: train,
        cargo,
        can_harvest,
        can_build,
        can_attack,
    }
}

pub fn base_units() -> Vec<UnitDef> {
    vec![
        unit(
            "worker", "Worker", "⛏", "Mines gold and constructs buildings. Defenceless.",
            70, 82, 0, 600, 10, 6, 50, 0, 1, 60, 45, true, true, false,
        ),
        unit(
            "soldier", "Infantry", "🎖", "Cheap rifle infantry. Good in numbers.",
            120, 105, 14, 1300, 5, 7, 80, 0, 1, 90, 0, false, false, true,
        ),
        unit(
            "tank", "Battle Tank", "🛡", "Armoured assault tank. Costs oil to field.",
            340, 78, 42, 2100, 9, 8, 220, 70, 3, 180, 0, false, false, true,
        ),
    ]
}

pub fn veteran_units() -> Vec<UnitDef> {
    let mut units = base_units();
    for u in &mut units {
        if u.id == "tank" {
            u.hp = 380;
            u.damage = 52;
            u.description = "Live-ops update: reinforced armour and a high-velocity gun.".to_string();
        }
    }
    units.push(unit(
        "mammoth", "Mammoth Tank", "☢", "Live-ops prototype. Devastating, slow and very expensive.",
        620, 64, 85, 2500, 12, 9, 420, 180, 5, 240, 0, false, false, true,
    ));
    units
}

#[allow(clippy::too_many_arguments)]
fn building(
    id: &str,
    name: &str,
    icon: &str,
    description: &str,
    hp: u32,
    width: u32,
    height: u32,
    gold: u32,
    oil: u32,
    build: u32,
    supply: u32,
    sight: u32,
    depot: bool,
    buildable: bool,
    oil_patch: bool,
    attack_damage: u32,
    attack_range: u32,
    attack_cooldown: u32,
    produces: &[&str],
) -> BuildingDef {
    BuildingDef {
        id: id.to_string(),
        name: name.to_string(),
        icon: icon.to_string(),
        description: description.to_string(),
        hp,
        width,
        height,
        cost_gold: gold,
        cost_oil: oil,
        build_ticks: build,
        supply,
        sight,
        is_depot: depot,
        buildable,
        requires_oil_patch: oil_patch,
        attack_damage,
        attack_range,
        attack_cooldown_ticks: attack_cooldown,
        produces: produces.iter().map(|s| s.to_string()).collect(),
    }
}

pub fn base_buildings() -> Vec<BuildingDef> {
    vec![
        building(
            "hq", "Headquarters", "🏰", "Trains workers, accepts gold and provides supply.",
            1800, 2, 2, 0, 0, 0, 10, 8, true, false, false, 0, 0, 0, &["worker"],
        ),
        building(
            "depot", "Supply Depot", "📦", "Accepts gold and raises the supply cap.",
            800, 2, 2, 150, 0, 120, 6, 6, true, true, false, 0, 0, 0, &[],
        ),
        building(
            "barracks", "Barracks", "🏕", "Trains infantry.",
            900, 2, 2, 220, 0, 150, 4, 6, false, true, false, 0, 0, 0, &["soldier"],
        ),
        building(
            "factory", "Factory", "🏭", "Builds battle tanks.",
            1100, 2, 2, 380, 140, 210, 4, 6, false, true, false, 0, 0, 0, &["tank"],
        ),
        building(
            "turret", "Gun Turret", "🎯", "Automatically fires at enemies in range.",
            550, 1, 1, 180, 20, 100, 0, 9, false, true, false, 22, 2900, 5, &[],
        ),
        building(
            "derrick", "Oil Derrick", "🛢", "Must be built on an oil field; pumps oil over time.",
            350, 1, 1, 120, 0, 90, 0, 4, false, true, true, 0, 0, 0, &[],
        ),
    ]
}

/// Live-ops overlay: one turret upgrade so published building data can change mid-session too.
pub fn fortified_buildings() -> Vec<BuildingDef> {
    let mut buildings = base_buildings();
    for b in &mut buildings {
        if b.id == "turret" {
            b.hp = 700;
            b.attack_damage = 30;
            b.description = "Live-ops update: reinforced bunker and heavier autocannon.".to_string();
        }
    }
    buildings
}

pub fn base_balance() -> BalanceConfig {
    BalanceConfig {
        starting_gold: Some(650),
        starting_oil: Some(120),
        starting_workers: Some(3),
        starting_soldiers: Some(1),
        map_width: Some(40),
        map_height: Some(32),
        wave_interval_ticks: Some(1500),
        first_wave_tick: Some(900),
        enemy_soldiers: Some(4),
        enemy_tanks: Some(1),
        enemy_turrets: Some(2),
        pump_interval_ticks: Some(30),
        oil_per_pump: Some(2),
        player_gold_nodes: Some(3),
        enemy_gold_nodes: Some(3),
        oil_nodes: Some(4),
        harvest_ticks: Some(40),
        wave_soldiers_base: Some(2),
        wave_tanks_every: Some(3),
    }
}

pub fn oil_rush_balance() -> BalanceConfig {
    BalanceConfig {
        pump_interval_ticks: Some(15),
        oil_per_pump: Some(3),
        ..BalanceConfig::default()
    }
}

/// Stress-test/training overlay: disable the scheduled enemy waves after genesis so a session can
/// run long enough to exercise next-event horizon jumps with no guest calls between clocks.
pub fn ceasefire_balance() -> BalanceConfig {
    BalanceConfig {
        wave_interval_ticks: Some(0),
        first_wave_tick: Some(0),
        ..BalanceConfig::default()
    }
}

fn units_pack(units: Vec<UnitDef>) -> StructuredValue {
    UnitCatalog { units }.to_structured_value()
}

fn buildings_pack(buildings: Vec<BuildingDef>) -> StructuredValue {
    BuildingCatalog { buildings }.to_structured_value()
}

pub fn build_bootstrap_packs() -> Vec<DataPack> {
    let (units_bytes, units_sha) = encode_value(&units_pack(base_units()));
    let (buildings_bytes, buildings_sha) = encode_value(&buildings_pack(base_buildings()));
    let (balance_bytes, balance_sha) = encode_value(&base_balance().to_structured_value());

    vec![
        DataPack {
            id: "units-base",
            title: "Base Unit Roster",
            icon: "🎖",
            applied_message: "Base unit roster loaded.",
            namespace: UNITS_NAMESPACE,
            schema_version: (1, 0, 0),
            mode: DataLoadMode::ReplaceAll,
            relative_file: "data/boswars.units.v1.0.0.wgqv",
            payload_bytes: units_bytes,
            sha256_hex: units_sha,
        },
        DataPack {
            id: "buildings-base",
            title: "Base Building Roster",
            icon: "🏭",
            applied_message: "Base building roster loaded.",
            namespace: BUILDINGS_NAMESPACE,
            schema_version: (1, 0, 0),
            mode: DataLoadMode::ReplaceAll,
            relative_file: "data/boswars.buildings.v1.0.0.wgqv",
            payload_bytes: buildings_bytes,
            sha256_hex: buildings_sha,
        },
        DataPack {
            id: "balance-base",
            title: "Sector Balance",
            icon: "⚖",
            applied_message: "Sector balance parameters loaded.",
            namespace: BALANCE_NAMESPACE,
            schema_version: (1, 0, 0),
            mode: DataLoadMode::ReplaceAll,
            relative_file: "data/boswars.balance.v1.0.0.wgqv",
            payload_bytes: balance_bytes,
            sha256_hex: balance_sha,
        },
    ]
}

pub fn build_live_ops_overlays() -> Vec<DataPack> {
    let (units_bytes, units_sha) = encode_value(&units_pack(veteran_units()));
    let (buildings_bytes, buildings_sha) = encode_value(&buildings_pack(fortified_buildings()));
    let (oil_bytes, oil_sha) = encode_value(&oil_rush_balance().to_structured_value());
    let (ceasefire_bytes, ceasefire_sha) =
        encode_value(&ceasefire_balance().to_structured_value());

    vec![
        DataPack {
            id: "veteran-arsenal",
            title: "Veteran Arsenal",
            icon: "☢",
            applied_message: "Live-Ops: Mammoth Tank unlocked and Battle Tank upgraded!",
            namespace: UNITS_NAMESPACE,
            schema_version: (1, 1, 0),
            mode: DataLoadMode::Overlay,
            relative_file: "data/boswars.units.veteran_arsenal.v1.1.0.wgqv",
            payload_bytes: units_bytes,
            sha256_hex: units_sha,
        },
        DataPack {
            id: "fortified-line",
            title: "Fortified Line",
            icon: "🎯",
            applied_message: "Live-Ops: Gun Turrets reinforced with heavier autocannons.",
            namespace: BUILDINGS_NAMESPACE,
            schema_version: (1, 1, 0),
            mode: DataLoadMode::Overlay,
            relative_file: "data/boswars.buildings.fortified_line.v1.1.0.wgqv",
            payload_bytes: buildings_bytes,
            sha256_hex: buildings_sha,
        },
        DataPack {
            id: "oil-rush",
            title: "Oil Rush",
            icon: "🛢",
            applied_message: "Live-Ops: Oil derricks pump twice as fast and yield more.",
            namespace: BALANCE_NAMESPACE,
            schema_version: (1, 1, 0),
            mode: DataLoadMode::Overlay,
            relative_file: "data/boswars.balance.oil_rush.v1.1.0.wgqv",
            payload_bytes: oil_bytes,
            sha256_hex: oil_sha,
        },
        DataPack {
            id: "ceasefire",
            title: "Training Ceasefire",
            icon: "🕊",
            applied_message: "Live-Ops: Enemy waves suspended for this session.",
            namespace: BALANCE_NAMESPACE,
            schema_version: (1, 2, 0),
            mode: DataLoadMode::Overlay,
            relative_file: "data/boswars.balance.ceasefire.v1.2.0.wgqv",
            payload_bytes: ceasefire_bytes,
            sha256_hex: ceasefire_sha,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn base_rosters_are_unique_and_playable() {
        let units = base_units();
        let ids: BTreeSet<&str> = units.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids.len(), units.len());
        assert!(units.iter().any(|u| u.can_harvest && u.can_build));
        assert!(units.iter().any(|u| u.can_attack));
        let buildings = base_buildings();
        let ids: BTreeSet<&str> = buildings.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids.len(), buildings.len());
        assert!(buildings.iter().any(|b| b.is_depot));
        assert!(buildings.iter().any(|b| b.attack_damage > 0));
        assert!(buildings.iter().any(|b| b.requires_oil_patch));
    }

    #[test]
    fn pack_encoding_is_deterministic() {
        let a = build_bootstrap_packs();
        let b = build_bootstrap_packs();
        assert_eq!(a.len(), 3);
        for (x, y) in a.iter().zip(b.iter()) {
            assert_eq!(x.payload_bytes, y.payload_bytes);
            assert_eq!(x.sha256_hex, y.sha256_hex);
            assert_eq!(x.sha256_hex.len(), 64);
        }
        assert_eq!(build_live_ops_overlays().len(), 4);
    }
}

