// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! The deterministic BosWars simulation.
//!
//! Everything here runs inside the game logic component. The host only sees typed
//! `structured-value` arenas: commands go in, events and a complete game view come out, and the
//! whole dynamic state can be exported, imported and hashed for WasmGameQueue replay validation.

use std::collections::BTreeMap;

use wasm_game_queue_guest::types::DomainEvent;

use crate::model::{BuildingDef, Combat, Destroyed, Event, GameOver, UnitDef};

pub const SUB: u32 = 1024;
pub const PLAYER: u32 = 0;
pub const ENEMY: u32 = 1;

pub const TERRAIN_GRASS: u32 = 0;
pub const TERRAIN_DIRT: u32 = 1;
pub const TERRAIN_FOREST: u32 = 2;
pub const TERRAIN_WATER: u32 = 3;
pub const TERRAIN_ROCK: u32 = 4;

pub const KIND_GOLD: u32 = 1;
pub const KIND_OIL: u32 = 2;

pub const STATE_IDLE: u32 = 0;
pub const STATE_MOVE: u32 = 1;
pub const STATE_ATTACK: u32 = 2;
pub const STATE_HARVEST: u32 = 3;
pub const STATE_BUILD: u32 = 4;
pub const STATE_ATTACK_MOVE: u32 = 5;
pub const STATE_GATHER: u32 = 6;
pub const STATE_RETURN: u32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Playing,
    Victory,
    Defeat,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Victory => "victory",
            Self::Defeat => "defeat",
        }
    }
    pub fn code(self) -> u32 {
        match self {
            Self::Playing => 0,
            Self::Victory => 1,
            Self::Defeat => 2,
        }
    }
    pub fn from_code(code: u32) -> Self {
        match code {
            1 => Self::Victory,
            2 => Self::Defeat,
            _ => Self::Playing,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Balance {
    pub starting_gold: u32,
    pub starting_oil: u32,
    pub starting_workers: u32,
    pub starting_soldiers: u32,
    pub map_width: u32,
    pub map_height: u32,
    pub wave_interval_ticks: u64,
    pub first_wave_tick: u64,
    pub enemy_soldiers: u32,
    pub enemy_tanks: u32,
    pub enemy_turrets: u32,
    pub pump_interval_ticks: u64,
    pub oil_per_pump: u32,
    pub player_gold_nodes: u32,
    pub enemy_gold_nodes: u32,
    pub oil_nodes: u32,
    pub harvest_ticks: u32,
    pub wave_soldiers_base: u32,
    pub wave_tanks_every: u32,
}

impl Default for Balance {
    fn default() -> Self {
        Self {
            starting_gold: 0,
            starting_oil: 0,
            starting_workers: 0,
            starting_soldiers: 0,
            map_width: 40,
            map_height: 32,
            wave_interval_ticks: 0,
            first_wave_tick: 0,
            enemy_soldiers: 0,
            enemy_tanks: 0,
            enemy_turrets: 0,
            pump_interval_ticks: 1,
            oil_per_pump: 0,
            player_gold_nodes: 0,
            enemy_gold_nodes: 0,
            oil_nodes: 0,
            harvest_ticks: 1,
            wave_soldiers_base: 1,
            wave_tanks_every: 3,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Map {
    pub width: u32,
    pub height: u32,
    pub terrain: Vec<u32>,
}

impl Map {
    pub fn idx(&self, x: u32, y: u32) -> u32 {
        y * self.width + x
    }
    pub fn tile(&self, x: u32, y: u32) -> u32 {
        if x >= self.width || y >= self.height {
            return TERRAIN_ROCK;
        }
        self.terrain[self.idx(x, y) as usize]
    }
    pub fn terrain_blocked(&self, x: u32, y: u32) -> bool {
        matches!(
            self.tile(x, y),
            TERRAIN_FOREST | TERRAIN_WATER | TERRAIN_ROCK
        )
    }
}

#[derive(Clone, Debug)]
pub struct Unit {
    pub id: u32,
    pub kind: String,
    pub owner: u32,
    /// Fixed-point subunits.
    pub x: u32,
    pub y: u32,
    pub hp: u32,
    pub state: u32,
    pub target: u32,
    pub resource: u32,
    /// Packed tile indices (`y * width + x`), next waypoint first.
    pub path: Vec<u32>,
    pub dest_x: u32,
    pub dest_y: u32,
    pub cooldown_until: u64,
    pub carry_kind: u32,
    pub carry_amount: u32,
    pub gather_until: u64,
    pub resume_harvest: bool,
    pub builder_target: u32,
}

impl Unit {
    pub fn tile(&self) -> (u32, u32) {
        (self.x / SUB, self.y / SUB)
    }
}

#[derive(Clone, Debug)]
pub struct TrainItem {
    pub unit_kind: String,
    pub remaining: u32,
    pub total: u32,
}

#[derive(Clone, Debug)]
pub struct Building {
    pub id: u32,
    pub kind: String,
    pub owner: u32,
    pub x: u32,
    pub y: u32,
    pub hp: u32,
    pub complete: bool,
    pub progress: u32,
    pub build_total: u32,
    pub builder: u32,
    pub train: Vec<TrainItem>,
    pub rally_x: u32,
    pub rally_y: u32,
    pub pump_until: u64,
    pub cooldown_until: u64,
}

impl Building {
    pub fn center(&self, defs: &BTreeMap<String, BuildingDef>) -> (u32, u32) {
        let (w, h) = defs
            .get(&self.kind)
            .map(|d| (d.width.max(1), d.height.max(1)))
            .unwrap_or((1, 1));
        (
            self.x * SUB + (w * SUB) / 2,
            self.y * SUB + (h * SUB) / 2,
        )
    }
    pub fn footprint(&self, defs: &BTreeMap<String, BuildingDef>) -> (u32, u32, u32, u32) {
        let d = defs.get(&self.kind);
        (
            self.x,
            self.y,
            d.map(|d| d.width.max(1)).unwrap_or(1),
            d.map(|d| d.height.max(1)).unwrap_or(1),
        )
    }
}

#[derive(Clone, Debug)]
pub struct ResourceNode {
    pub id: u32,
    pub kind: u32,
    pub x: u32,
    pub y: u32,
    pub amount: u32,
    pub max_amount: u32,
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub x2: f64,
    pub y2: f64,
    pub until: u64,
}

#[derive(Clone, Debug)]
pub struct Sim {
    pub tick: u64,
    pub seed: u64,
    pub next_id: u32,
    pub gold: u32,
    pub oil: u32,
    pub phase: Phase,
    pub wave: u32,
    pub next_wave_tick: u64,
    pub map: Map,
    pub explored: Vec<bool>,
    pub units: BTreeMap<u32, Unit>,
    pub buildings: BTreeMap<u32, Building>,
    pub resources: BTreeMap<u32, ResourceNode>,
    pub unit_defs: BTreeMap<String, UnitDef>,
    pub building_defs: BTreeMap<String, BuildingDef>,
    pub balance: Balance,
    pub balance_loaded: bool,
    pub genesis: bool,
    pub effects: Vec<Effect>,
    pub action_message: String,
    pub last_tick_stepped: u64,
}

impl Default for Sim {
    fn default() -> Self {
        Self {
            tick: 0,
            seed: 0,
            next_id: 1,
            gold: 0,
            oil: 0,
            phase: Phase::Playing,
            wave: 0,
            next_wave_tick: 0,
            map: Map::default(),
            explored: Vec::new(),
            units: BTreeMap::new(),
            buildings: BTreeMap::new(),
            resources: BTreeMap::new(),
            unit_defs: BTreeMap::new(),
            building_defs: BTreeMap::new(),
            balance: Balance::default(),
            balance_loaded: false,
            genesis: false,
            effects: Vec::new(),
            action_message: String::new(),
            last_tick_stepped: 0,
        }
    }
}

pub(crate) fn alloc_id(sim: &mut Sim) -> u32 {
    let id = sim.next_id;
    sim.next_id = sim.next_id.saturating_add(1).max(1);
    id
}

pub(crate) fn unit_radius(unit: &Unit) -> u32 {
    match unit.kind.as_str() {
        "tank" => 260,
        "mammoth" => 340,
        "soldier" => 190,
        _ => 170,
    }
}

fn isqrt_u64(value: u64) -> u64 {
    if value == 0 {
        return 0;
    }
    let mut x = value;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + value / x) / 2;
    }
    x
}

pub(crate) fn distance_sq(ax: u32, ay: u32, bx: u32, by: u32) -> u64 {
    let dx = ax as i64 - bx as i64;
    let dy = ay as i64 - by as i64;
    (dx * dx + dy * dy) as u64
}

pub(crate) fn distance(ax: u32, ay: u32, bx: u32, by: u32) -> u32 {
    isqrt_u64(distance_sq(ax, ay, bx, by)) as u32
}

/// Distance from a point to a building footprint, in subunits (0 when inside it).
pub(crate) fn distance_to_footprint(
    px: u32,
    py: u32,
    bx: u32,
    by: u32,
    bw: u32,
    bh: u32,
) -> u32 {
    let min_x = bx.saturating_mul(SUB);
    let max_x = bw.max(1).saturating_mul(SUB).saturating_add(min_x);
    let min_y = by.saturating_mul(SUB);
    let max_y = bh.max(1).saturating_mul(SUB).saturating_add(min_y);
    let cx = px.clamp(min_x, max_x);
    let cy = py.clamp(min_y, max_y);
    distance(px, py, cx, cy)
}

pub(crate) fn pack(width: u32, x: u32, y: u32) -> u32 {
    y * width + x
}

impl Sim {
    pub fn unit_def(&self, kind: &str) -> Option<&UnitDef> {
        self.unit_defs.get(kind)
    }

    pub fn building_def(&self, kind: &str) -> Option<&BuildingDef> {
        self.building_defs.get(kind)
    }

    pub fn unit_max_hp(&self, kind: &str) -> u32 {
        self.unit_def(kind).map(|d| d.hp).unwrap_or(1)
    }

    pub fn building_max_hp(&self, kind: &str) -> u32 {
        self.building_def(kind).map(|d| d.hp).unwrap_or(1)
    }

    pub fn blocked(&self) -> Vec<bool> {
        let mut blocked = vec![false; (self.map.width * self.map.height) as usize];
        for (i, tile) in self.map.terrain.iter().enumerate() {
            blocked[i] = matches!(*tile, TERRAIN_FOREST | TERRAIN_WATER | TERRAIN_ROCK);
        }
        for b in self.buildings.values() {
            if b.hp == 0 {
                continue;
            }
            let (bx, by, bw, bh) = b.footprint(&self.building_defs);
            for y in by..by + bh {
                for x in bx..bx + bw {
                    if x < self.map.width && y < self.map.height {
                        blocked[self.map.idx(x, y) as usize] = true;
                    }
                }
            }
        }
        blocked
    }

    pub fn resource_at(&self, x: u32, y: u32) -> Option<&ResourceNode> {
        self.resources.values().find(|r| r.x == x && r.y == y && r.amount > 0)
    }

    pub fn has_derrick(&self, resource_id: u32) -> bool {
        let Some(resource) = self.resources.get(&resource_id) else {
            return false;
        };
        self.buildings.values().any(|b| {
            b.hp > 0
                && b.complete
                && self
                    .building_def(&b.kind)
                    .is_some_and(|d| d.requires_oil_patch)
                && b.x == resource.x
                && b.y == resource.y
        })
    }

    /// Adds a unit at the centre of a tile. Returns its id.
    pub fn spawn_unit(&mut self, kind: &str, owner: u32, tx: u32, ty: u32) -> Option<u32> {
        let def = self.unit_defs.get(kind)?.clone();
        let id = alloc_id(self);
        self.units.insert(
            id,
            Unit {
                id,
                kind: kind.to_string(),
                owner,
                x: tx * SUB + SUB / 2,
                y: ty * SUB + SUB / 2,
                hp: def.hp,
                state: STATE_IDLE,
                target: 0,
                resource: 0,
                path: Vec::new(),
                dest_x: tx,
                dest_y: ty,
                cooldown_until: 0,
                carry_kind: 0,
                carry_amount: 0,
                gather_until: 0,
                resume_harvest: false,
                builder_target: 0,
            },
        );
        Some(id)
    }

    /// A free passable tile near `(cx, cy)`, searched in deterministic rings.
    pub fn spawn_tile_near(&self, cx: u32, cy: u32) -> Option<(u32, u32)> {
        let blocked = self.blocked();
        for radius in 0..12u32 {
            for dy in -(radius as i32)..=(radius as i32) {
                for dx in -(radius as i32)..=(radius as i32) {
                    if dx.abs() != radius as i32 && dy.abs() != radius as i32 {
                        continue;
                    }
                    let x = cx as i32 + dx;
                    let y = cy as i32 + dy;
                    if x < 0 || y < 0 || x >= self.map.width as i32 || y >= self.map.height as i32 {
                        continue;
                    }
                    let (x, y) = (x as u32, y as u32);
                    let idx = self.map.idx(x, y) as usize;
                    if blocked[idx] {
                        continue;
                    }
                    if self.resource_at(x, y).is_some() {
                        continue;
                    }
                    if self.units.values().any(|u| u.tile() == (x, y) && u.hp > 0) {
                        continue;
                    }
                    return Some((x, y));
                }
            }
        }
        None
    }

    pub fn can_place(
        &self,
        def: &BuildingDef,
        x: u32,
        y: u32,
        require_explored: bool,
    ) -> Result<(), String> {
        let w = def.width.max(1);
        let h = def.height.max(1);
        if x + w > self.map.width || y + h > self.map.height {
            return Err("The building does not fit on the map.".to_string());
        }
        let mut oil_tiles = 0;
        for ty in y..y + h {
            for tx in x..x + w {
                if self.map.terrain_blocked(tx, ty) {
                    return Err("The ground there is not buildable.".to_string());
                }
                if require_explored && !self.explored[self.map.idx(tx, ty) as usize] {
                    return Err("You cannot build in unexplored territory.".to_string());
                }
                if let Some(r) = self.resource_at(tx, ty) {
                    if r.kind == KIND_OIL && def.requires_oil_patch {
                        oil_tiles += 1;
                    } else if r.kind == KIND_GOLD {
                        return Err("A gold field is in the way.".to_string());
                    } else {
                        return Err("An oil field is in the way; build an Oil Derrick there.".to_string());
                    }
                }
                if self.units.values().any(|u| u.hp > 0 && u.tile() == (tx, ty)) {
                    return Err("A unit is standing there.".to_string());
                }
                if self.buildings.values().any(|b| {
                    if b.hp == 0 {
                        return false;
                    }
                    let (bx, by, bw, bh) = b.footprint(&self.building_defs);
                    tx >= bx && tx < bx + bw && ty >= by && ty < by + bh
                }) {
                    return Err("Another building is in the way.".to_string());
                }
            }
        }
        if def.requires_oil_patch && oil_tiles != w * h {
            return Err("Oil derricks must be placed on an oil field.".to_string());
        }
        Ok(())
    }

    pub fn update_explored(&mut self) {
        if self.map.terrain.is_empty() {
            return;
        }
        let mut visible = vec![false; (self.map.width * self.map.height) as usize];
        for u in self.units.values() {
            if u.owner == PLAYER && u.hp > 0 {
                if let Some(def) = self.unit_def(&u.kind) {
                    mark_circle(
                        &mut visible,
                        self.map.width,
                        self.map.height,
                        u.x,
                        u.y,
                        def.sight.saturating_mul(SUB),
                    );
                }
            }
        }
        for b in self.buildings.values() {
            if b.owner == PLAYER && b.hp > 0 {
                if let Some(def) = self.building_def(&b.kind) {
                    let (cx, cy) = b.center(&self.building_defs);
                    mark_circle(
                        &mut visible,
                        self.map.width,
                        self.map.height,
                        cx,
                        cy,
                        def.sight.saturating_mul(SUB),
                    );
                }
            }
        }
        for (i, v) in visible.into_iter().enumerate() {
            if v {
                self.explored[i] = true;
            }
        }
    }

    pub(crate) fn visible_mask(&self) -> Vec<bool> {
        let mut visible = vec![false; (self.map.width * self.map.height) as usize];
        if self.map.terrain.is_empty() {
            return visible;
        }
        for u in self.units.values() {
            if u.owner == PLAYER && u.hp > 0 {
                if let Some(def) = self.unit_def(&u.kind) {
                    mark_circle(
                        &mut visible,
                        self.map.width,
                        self.map.height,
                        u.x,
                        u.y,
                        def.sight.saturating_mul(SUB),
                    );
                }
            }
        }
        for b in self.buildings.values() {
            if b.owner == PLAYER && b.hp > 0 {
                if let Some(def) = self.building_def(&b.kind) {
                    let (cx, cy) = b.center(&self.building_defs);
                    mark_circle(
                        &mut visible,
                        self.map.width,
                        self.map.height,
                        cx,
                        cy,
                        def.sight.saturating_mul(SUB),
                    );
                }
            }
        }
        visible
    }

    pub fn supply_cap(&self) -> u32 {
        self.buildings
            .values()
            .filter(|b| b.owner == PLAYER && b.complete && b.hp > 0)
            .filter_map(|b| self.building_def(&b.kind).map(|d| d.supply))
            .sum()
    }

    pub fn supply_used(&self) -> u32 {
        self.units
            .values()
            .filter(|u| u.owner == PLAYER && u.hp > 0)
            .filter_map(|u| self.unit_def(&u.kind).map(|d| d.supply))
            .sum()
    }

    pub fn supply_queued(&self) -> u32 {
        self.buildings
            .values()
            .filter(|b| b.owner == PLAYER && b.hp > 0)
            .flat_map(|b| b.train.iter())
            .filter_map(|t| self.unit_def(&t.unit_kind).map(|d| d.supply))
            .sum()
    }

    pub fn player_hq(&self) -> Option<&Building> {
        self.buildings
            .values()
            .find(|b| b.owner == PLAYER && b.kind == "hq" && b.hp > 0)
    }

    pub fn enemy_hq(&self) -> Option<&Building> {
        self.buildings
            .values()
            .find(|b| b.owner == ENEMY && b.kind == "hq" && b.hp > 0)
    }

    pub(crate) fn event_combat(
        &mut self,
        attacker_id: u32,
        target_id: u32,
        damage: u32,
        killed: bool,
        out: &mut Vec<DomainEvent>,
    ) {
        let Some((ax, ay, tx, ty)) = self
            .entity_position(attacker_id)
            .zip(self.entity_position(target_id))
            .map(|((ax, ay), (tx, ty))| (ax, ay, tx, ty))
        else {
            return;
        };
        let msg = if killed {
            format!("Target #{target_id} destroyed.")
        } else {
            format!("Hit #{target_id} for {damage}.")
        };
        out.push(crate::emit(Event::Combat(Combat {
            attacker_id,
            target_id,
            attacker_x: ax as f64 / SUB as f64,
            attacker_y: ay as f64 / SUB as f64,
            target_x: tx as f64 / SUB as f64,
            target_y: ty as f64 / SUB as f64,
            damage,
            killed,
            message: msg,
        })));
    }

    pub(crate) fn entity_position(&self, id: u32) -> Option<(u32, u32)> {
        if let Some(u) = self.units.get(&id) {
            return Some((u.x, u.y));
        }
        if let Some(b) = self.buildings.get(&id) {
            return Some(b.center(&self.building_defs));
        }
        None
    }

    pub(crate) fn target_radius(&self, id: u32) -> u32 {
        if let Some(b) = self.buildings.get(&id) {
            if let Some(def) = self.building_def(&b.kind) {
                return def.width.max(def.height) * SUB / 2;
            }
        }
        if let Some(u) = self.units.get(&id) {
            return unit_radius(u);
        }
        0
    }

    pub(crate) fn enemy_of(&self, owner: u32) -> u32 {
        if owner == PLAYER { ENEMY } else { PLAYER }
    }

    pub(crate) fn entity_alive(&self, id: u32) -> bool {
        self.units.get(&id).is_some_and(|u| u.hp > 0)
            || self.buildings.get(&id).is_some_and(|b| b.hp > 0)
    }

    pub(crate) fn target_enemy(&self, actor_owner: u32, target_id: u32) -> bool {
        if let Some(u) = self.units.get(&target_id) {
            return u.hp > 0 && u.owner != actor_owner;
        }
        if let Some(b) = self.buildings.get(&target_id) {
            return b.hp > 0 && b.owner != actor_owner;
        }
        false
    }

    pub(crate) fn find_enemy_near(&self, owner: u32, x: u32, y: u32, radius: u32) -> Option<u32> {
        let enemy = self.enemy_of(owner);
        let radius_sq = (radius as u64).pow(2);
        let mut best: Option<(u64, u32)> = None;
        for u in self.units.values() {
            if u.owner != enemy || u.hp == 0 {
                continue;
            }
            let d = distance_sq(x, y, u.x, u.y);
            if d <= radius_sq {
                let key = (d, u.id);
                if best.is_none_or(|b| key < b) {
                    best = Some(key);
                }
            }
        }
        for b in self.buildings.values() {
            if b.owner != enemy || b.hp == 0 {
                continue;
            }
            let (cx, cy) = b.center(&self.building_defs);
            let d = distance_sq(x, y, cx, cy);
            let reach = (radius + self.target_radius(b.id)) as u64;
            if d <= reach * reach {
                let key = (d, b.id);
                if best.is_none_or(|b| key < b) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, id)| id)
    }

    pub fn apply_damage(&mut self, target_id: u32, amount: u32) -> Option<(bool, u32, u32, String, u32)> {
        if let Some(u) = self.units.get_mut(&target_id) {
            if u.hp == 0 {
                return None;
            }
            u.hp = u.hp.saturating_sub(amount);
            let killed = u.hp == 0;
            return Some((killed, u.x / SUB, u.y / SUB, "unit".to_string(), u.owner));
        }
        if let Some(b) = self.buildings.get_mut(&target_id) {
            if b.hp == 0 {
                return None;
            }
            b.hp = b.hp.saturating_sub(amount);
            let killed = b.hp == 0;
            let (x, y) = (b.x, b.y);
            return Some((killed, x, y, "building".to_string(), b.owner));
        }
        None
    }

    pub(crate) fn cleanup_dead(&mut self, out: &mut Vec<DomainEvent>) {
        let dead_units: Vec<(u32, String, u32, u32, u32)> = self
            .units
            .values()
            .filter(|u| u.hp == 0)
            .map(|u| (u.id, u.kind.clone(), u.owner, u.x / SUB, u.y / SUB))
            .collect();
        for (id, kind, owner, x, y) in dead_units {
            self.units.remove(&id);
            let owner_name = if owner == PLAYER { "Your" } else { "Enemy" };
            out.push(crate::emit(Event::Destroyed(Destroyed {
                entity_id: id,
                kind: "unit".to_string(),
                owner,
                x,
                y,
                message: format!("{owner_name} {kind} was destroyed."),
            })));
        }

        let dead_buildings: Vec<(u32, String, u32, u32, u32, bool)> = self
            .buildings
            .values()
            .filter(|b| b.hp == 0)
            .map(|b| {
                let def = self.building_def(&b.kind);
                (
                    b.id,
                    b.kind.clone(),
                    b.owner,
                    b.x,
                    b.y,
                    def.is_some_and(|d| d.requires_oil_patch),
                )
            })
            .collect();
        for (id, kind, owner, x, y, was_derrick) in dead_buildings {
            self.buildings.remove(&id);
            // Any worker constructing this site goes idle.
            for u in self.units.values_mut() {
                if u.builder_target == id || u.target == id {
                    if u.state == STATE_BUILD {
                        u.state = STATE_IDLE;
                        u.builder_target = 0;
                    }
                    if u.target == id {
                        u.state = STATE_IDLE;
                        u.target = 0;
                        u.path.clear();
                    }
                }
            }
            let owner_name = if owner == PLAYER { "Your" } else { "Enemy" };
            let suffix = if was_derrick { " The oil field is free again." } else { "" };
            out.push(crate::emit(Event::Destroyed(Destroyed {
                entity_id: id,
                kind: "building".to_string(),
                owner,
                x,
                y,
                message: format!("{owner_name} {kind} was destroyed.{suffix}"),
            })));
        }

        let depleted: Vec<u32> = self
            .resources
            .values()
            .filter(|r| r.amount == 0)
            .map(|r| r.id)
            .collect();
        for id in depleted {
            self.resources.remove(&id);
        }
        for u in self.units.values_mut() {
            if u.resource != 0 && !self.resources.contains_key(&u.resource) {
                if u.state == STATE_HARVEST || u.state == STATE_GATHER {
                    u.state = if u.carry_amount > 0 { STATE_RETURN } else { STATE_IDLE };
                    u.resource = 0;
                }
            }
        }

        if self.phase == Phase::Playing {
            if self.player_hq().is_none() {
                self.phase = Phase::Defeat;
                out.push(crate::emit(Event::GameOver(GameOver {
                    victory: false,
                    message: "Your headquarters has fallen. The enemy has won.".to_string(),
                })));
            } else if self.enemy_hq().is_none() {
                self.phase = Phase::Victory;
                out.push(crate::emit(Event::GameOver(GameOver {
                    victory: true,
                    message: "Enemy headquarters destroyed. The sector is yours!".to_string(),
                })));
            }
        }
    }
}

pub(crate) fn mark_circle(
    mask: &mut [bool],
    width: u32,
    height: u32,
    cx: u32,
    cy: u32,
    radius: u32,
) {
    if width == 0 || height == 0 {
        return;
    }
    let center_x = cx as i64;
    let center_y = cy as i64;
    let r = radius as i64;
    let min_x = ((center_x - r) / SUB as i64).max(0) as u32;
    let max_x = ((center_x + r) / SUB as i64).min(width as i64 - 1) as u32;
    let min_y = ((center_y - r) / SUB as i64).max(0) as u32;
    let max_y = ((center_y + r) / SUB as i64).min(height as i64 - 1) as u32;
    let r2 = r * r;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as i64 * SUB as i64 + SUB as i64 / 2;
            let py = y as i64 * SUB as i64 + SUB as i64 / 2;
            let dx = px - center_x;
            let dy = py - center_y;
            if dx * dx + dy * dy <= r2 {
                mask[(y * width + x) as usize] = true;
            }
        }
    }
}




