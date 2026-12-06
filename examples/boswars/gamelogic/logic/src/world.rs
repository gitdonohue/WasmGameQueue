// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Deterministic map generation and session genesis.

use std::collections::VecDeque;

use wasm_game_queue_guest::DeterministicRng;

use crate::model::{BuildingDef, UnitDef};
use crate::sim::{
    alloc_id, Building, Map, Phase, ResourceNode, Sim, ENEMY, KIND_GOLD, KIND_OIL, PLAYER, SUB,
    TERRAIN_DIRT, TERRAIN_FOREST, TERRAIN_GRASS, TERRAIN_ROCK, TERRAIN_WATER,
};

const REQUIRED_UNITS: [&str; 3] = ["worker", "soldier", "tank"];
const REQUIRED_BUILDINGS: [&str; 6] = ["hq", "depot", "barracks", "factory", "turret", "derrick"];

impl Sim {
    pub fn catalogs_ready(&self) -> bool {
        REQUIRED_UNITS.iter().all(|id| self.unit_defs.contains_key(*id))
            && REQUIRED_BUILDINGS
                .iter()
                .all(|id| self.building_defs.contains_key(*id))
    }

    pub fn maybe_genesis(&mut self) {
        if self.genesis || !self.balance_loaded || !self.catalogs_ready() {
            return;
        }
        self.generate_world();
        self.genesis = true;
    }

    fn generate_world(&mut self) {
        let width = self.balance.map_width.clamp(24, 64);
        let height = self.balance.map_height.clamp(20, 64);
        self.map = Map {
            width,
            height,
            terrain: vec![TERRAIN_GRASS; (width * height) as usize],
        };
        self.explored = vec![false; (width * height) as usize];
        self.units.clear();
        self.buildings.clear();
        self.resources.clear();
        self.effects.clear();
        self.wave = 0;
        self.phase = Phase::Playing;
        self.gold = self.balance.starting_gold;
        self.oil = self.balance.starting_oil;
        self.next_id = 1;

        let player_base = (4u32, height.saturating_sub(7));
        let enemy_base = (width.saturating_sub(6), 5u32);
        let mut protected: Vec<bool> = vec![false; (width * height) as usize];
        protect_radius(&mut protected, width, height, player_base.0, player_base.1, 4);
        protect_radius(&mut protected, width, height, enemy_base.0, enemy_base.1, 4);

        // A dirt road makes the two bases readable and guarantees a central route.
        for (x, y) in line(player_base.0 + 1, player_base.1 + 1, enemy_base.0 + 1, enemy_base.1 + 1) {
            self.map.terrain[(y * width + x) as usize] = TERRAIN_DIRT;
            protected[(y * width + x) as usize] = true;
        }

        let gold_amount = 3_200u32;
        let oil_amount = 2_500u32;
        let mut nodes: Vec<(u32, u32, u32, u32)> = Vec::new();
        let player_gold = [
            (player_base.0 + 5, player_base.1 + 1),
            (player_base.0 + 7, player_base.1 - 3),
            (player_base.0 + 2, player_base.1 - 5),
            (player_base.0 + 8, player_base.1 + 3),
        ];
        for (i, (x, y)) in player_gold.iter().take(self.balance.player_gold_nodes as usize).enumerate() {
            nodes.push((*x, *y, KIND_GOLD, gold_amount + i as u32 * 100));
        }
        let enemy_gold = [
            (enemy_base.0 - 5, enemy_base.1 - 1),
            (enemy_base.0 - 7, enemy_base.1 + 3),
            (enemy_base.0 - 2, enemy_base.1 + 5),
            (enemy_base.0 - 8, enemy_base.1 - 3),
        ];
        for (i, (x, y)) in enemy_gold.iter().take(self.balance.enemy_gold_nodes as usize).enumerate() {
            nodes.push((*x, *y, KIND_GOLD, gold_amount + i as u32 * 100));
        }
        let oil_spots = [
            (width / 2, height / 2),
            (width / 2 + 3, height / 2 - 2),
            (width / 2 - 3, height / 2 + 2),
            (width / 2 + 1, height / 2 - 6),
            (width / 2 - 1, height / 2 + 6),
        ];
        for (x, y) in oil_spots.iter().take(self.balance.oil_nodes as usize) {
            nodes.push((*x, *y, KIND_OIL, oil_amount));
        }
        // Two contested gold fields keep the middle of the map valuable.
        if width >= 32 {
            nodes.push((width / 2 - 5, height / 3, KIND_GOLD, 5_000));
            nodes.push((width / 2 + 5, height - height / 3, KIND_GOLD, 5_000));
        }
        nodes.sort_unstable();
        nodes.dedup();

        let mut rng = DeterministicRng::from_seed(self.seed ^ 0xB05A_2F17_1D4A_0001);
        for (x, y, kind, amount) in nodes {
            if x < width && y < height && self.map.idx(x, y) < self.map.terrain.len() as u32 {
                let id = alloc_id(self);
                self.resources.insert(
                    id,
                    ResourceNode {
                        id,
                        kind,
                        x,
                        y,
                        amount,
                        max_amount: amount,
                    },
                );
                protect_radius(&mut protected, width, height, x, y, 2);
            }
        }

        // Scattered dirt, forests, rocks and a lake. Protected tiles stay clear.
        for _ in 0..(width * height / 12) {
            let x = rng.next_bounded(width as usize) as u32;
            let y = rng.next_bounded(height as usize) as u32;
            let idx = (y * width + x) as usize;
            if !protected[idx] && self.map.terrain[idx] == TERRAIN_GRASS {
                self.map.terrain[idx] = TERRAIN_DIRT;
            }
        }
        for _ in 0..14 {
            let cx = 5 + rng.next_bounded((width - 10) as usize) as u32;
            let cy = 4 + rng.next_bounded((height - 8) as usize) as u32;
            let radius = 2 + rng.next_bounded(2) as u32;
            for (x, y) in disc(cx, cy, radius) {
                if x < width && y < height {
                    let idx = (y * width + x) as usize;
                    if !protected[idx] && !self.map.terrain_blocked(x, y) {
                        self.map.terrain[idx] = TERRAIN_FOREST;
                    }
                }
            }
        }
        for _ in 0..24 {
            let cx = 3 + rng.next_bounded((width - 6) as usize) as u32;
            let cy = 3 + rng.next_bounded((height - 6) as usize) as u32;
            let radius = rng.next_bounded(2) as u32;
            for (x, y) in disc(cx, cy, radius) {
                if x < width && y < height {
                    let idx = (y * width + x) as usize;
                    if !protected[idx] && !self.map.terrain_blocked(x, y) {
                        self.map.terrain[idx] = TERRAIN_ROCK;
                    }
                }
            }
        }
        let lake_x = width.saturating_mul(3) / 4;
        let lake_y = height.saturating_mul(3) / 4;
        for (x, y) in disc(lake_x, lake_y, 4) {
            if x < width && y < height {
                let idx = (y * width + x) as usize;
                if !protected[idx] && !self.map.terrain_blocked(x, y) {
                    self.map.terrain[idx] = TERRAIN_WATER;
                }
            }
        }

        // Keep a connected battlefield: carve a road to every objective that is cut off.
        let mut targets: Vec<(u32, u32)> = self.resources.values().map(|r| (r.x, r.y)).collect();
        targets.push(enemy_base);
        self.ensure_connected(player_base, &targets, &mut rng);

        self.place_starting_base(player_base, PLAYER);
        self.place_starting_base(enemy_base, ENEMY);
        self.update_explored();
        self.next_wave_tick = self.balance.first_wave_tick;
        self.action_message = "Secure the sector. Build up, take the oil fields, and destroy the enemy HQ.".to_string();
    }

    fn ensure_connected(&mut self, start: (u32, u32), targets: &[(u32, u32)], rng: &mut DeterministicRng) {
        let width = self.map.width;
        let height = self.map.height;
        for &(tx, ty) in targets {
            let blocked = self.map_blocked_terrain();
            let start_idx = start.1.min(height - 1) * width + start.0.min(width - 1);
            let target_idx = ty.min(height - 1) * width + tx.min(width - 1);
            if self.reachable(&blocked, start_idx, target_idx) {
                continue;
            }
            for (x, y) in line(start.0, start.1, tx, ty) {
                if x < width && y < height {
                    let idx = (y * width + x) as usize;
                    if matches!(
                        self.map.terrain[idx],
                        TERRAIN_FOREST | TERRAIN_WATER | TERRAIN_ROCK
                    ) {
                        self.map.terrain[idx] = TERRAIN_DIRT;
                    }
                }
            }
            // A little deterministic noise on the new road avoids a perfectly straight scar.
            for _ in 0..8 {
                let x = rng.next_bounded(width as usize) as u32;
                let y = rng.next_bounded(height as usize) as u32;
                let idx = (y * width + x) as usize;
                if self.map.terrain[idx] == TERRAIN_GRASS {
                    self.map.terrain[idx] = TERRAIN_DIRT;
                }
            }
        }
    }

    fn map_blocked_terrain(&self) -> Vec<bool> {
        self.map
            .terrain
            .iter()
            .map(|t| matches!(*t, TERRAIN_FOREST | TERRAIN_WATER | TERRAIN_ROCK))
            .collect()
    }

    fn reachable(&self, blocked: &[bool], start: u32, goal: u32) -> bool {
        if start as usize >= blocked.len() || goal as usize >= blocked.len() {
            return false;
        }
        if blocked[goal as usize] {
            // Try any open neighbour of the goal.
            let gx = goal % self.map.width;
            let gy = goal / self.map.width;
            for (dx, dy) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
                let nx = gx as i32 + dx;
                let ny = gy as i32 + dy;
                if nx >= 0 && ny >= 0 && nx < self.map.width as i32 && ny < self.map.height as i32 {
                    let nidx = ny as u32 * self.map.width + nx as u32;
                    if !blocked[nidx as usize] && self.reachable(blocked, start, nidx) {
                        return true;
                    }
                }
            }
            return false;
        }
        let mut seen = vec![false; blocked.len()];
        let mut queue = VecDeque::new();
        seen[start as usize] = true;
        queue.push_back(start);
        while let Some(idx) = queue.pop_front() {
            if idx == goal {
                return true;
            }
            let x = idx % self.map.width;
            let y = idx / self.map.width;
            for (dx, dy) in [(0i32, -1i32), (1, 0), (0, 1), (-1, 0)] {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx < 0 || ny < 0 || nx >= self.map.width as i32 || ny >= self.map.height as i32 {
                    continue;
                }
                let nidx = ny as u32 * self.map.width + nx as u32;
                if !seen[nidx as usize] && !blocked[nidx as usize] {
                    seen[nidx as usize] = true;
                    queue.push_back(nidx);
                }
            }
        }
        false
    }

    fn place_starting_base(&mut self, base: (u32, u32), owner: u32) {
        let hq_x = base.0;
        let hq_y = base.1;
        self.place_starting_building("hq", owner, hq_x, hq_y);
        if owner == ENEMY {
            self.place_starting_building("barracks", owner, hq_x.saturating_sub(4), hq_y + 3);
            let turret_spots = [(hq_x + 3, hq_y - 1), (hq_x - 1, hq_y + 3)];
            for (x, y) in turret_spots.iter().take(self.balance.enemy_turrets as usize) {
                self.place_starting_building("turret", owner, *x, *y);
            }
            for i in 0..self.balance.enemy_soldiers {
                if let Some((x, y)) = self.spawn_tile_near(hq_x + 1, hq_y - 3 + i % 2) {
                    self.spawn_unit("soldier", owner, x, y);
                }
            }
            for i in 0..self.balance.enemy_tanks {
                if let Some((x, y)) = self.spawn_tile_near(hq_x - 3, hq_y - 3 + i % 2) {
                    self.spawn_unit("tank", owner, x, y);
                }
            }
        } else {
            let worker_count = self.balance.starting_workers;
            for i in 0..worker_count {
                if let Some((x, y)) = self.spawn_tile_near(hq_x + 3 + i % 2, hq_y + 2) {
                    self.spawn_unit("worker", owner, x, y);
                }
            }
            for i in 0..self.balance.starting_soldiers {
                if let Some((x, y)) = self.spawn_tile_near(hq_x + 2, hq_y - 2 - i % 2) {
                    self.spawn_unit("soldier", owner, x, y);
                }
            }
        }
    }

    fn place_starting_building(&mut self, kind: &str, owner: u32, x: u32, y: u32) -> Option<u32> {
        let def = self.building_defs.get(kind)?.clone();
        let mut actual = (x, y);
        for radius in 0..8u32 {
            let mut found = None;
            for dy in 0..=radius {
                for dx in 0..=radius {
                    for (sx, sy) in [
                        (x.saturating_sub(dx), y.saturating_sub(dy)),
                        (x + dx, y.saturating_sub(dy)),
                        (x.saturating_sub(dx), y + dy),
                        (x + dx, y + dy),
                    ] {
                        if self.can_place(&def, sx, sy, false).is_ok() {
                            found = Some((sx, sy));
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if let Some(pos) = found {
                actual = pos;
                break;
            }
        }
        if self.can_place(&def, actual.0, actual.1, false).is_err() {
            return None;
        }
        let id = alloc_id(self);
        self.buildings.insert(
            id,
            Building {
                id,
                kind: kind.to_string(),
                owner,
                x: actual.0,
                y: actual.1,
                hp: def.hp,
                complete: true,
                progress: def.build_ticks,
                build_total: def.build_ticks,
                builder: 0,
                train: Vec::new(),
                rally_x: actual.0,
                rally_y: actual.1 + def.height,
                pump_until: 0,
                cooldown_until: 0,
            },
        );
        Some(id)
    }
}

fn line(x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<(u32, u32)> {
    let mut points = Vec::new();
    let mut x0 = x0 as i32;
    let mut y0 = y0 as i32;
    let x1 = x1 as i32;
    let y1 = y1 as i32;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x0 >= 0 && y0 >= 0 {
            points.push((x0 as u32, y0 as u32));
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
    points
}

fn disc(cx: u32, cy: u32, radius: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for dy in -(radius as i32)..=(radius as i32) {
        for dx in -(radius as i32)..=(radius as i32) {
            if dx * dx + dy * dy <= (radius * radius) as i32 {
                let x = cx as i32 + dx;
                let y = cy as i32 + dy;
                if x >= 0 && y >= 0 {
                    out.push((x as u32, y as u32));
                }
            }
        }
    }
    out
}

/// Fills the unit and building catalogs from static data packs. Kept here so the pack loader in
/// `gamelogic.rs` stays about protocol concerns.
pub fn merge_unit_defs(target: &mut std::collections::BTreeMap<String, UnitDef>, units: Vec<UnitDef>, replace: bool) {
    if replace {
        target.clear();
    }
    for unit in units {
        target.insert(unit.id.clone(), unit);
    }
}

pub fn merge_building_defs(
    target: &mut std::collections::BTreeMap<String, BuildingDef>,
    buildings: Vec<BuildingDef>,
    replace: bool,
) {
    if replace {
        target.clear();
    }
    for b in buildings {
        target.insert(b.id.clone(), b);
    }
}

#[allow(dead_code)]
pub fn tiles_for_footprint(x: u32, y: u32, w: u32, h: u32) -> Vec<u32> {
    let mut out = Vec::new();
    for ty in y..y + h {
        for tx in x..x + w {
            out.push(ty * 4096 + tx);
        }
    }
    out
}

#[allow(dead_code)]
pub fn sub_center(x: u32, y: u32) -> (u32, u32) {
    (x * SUB + SUB / 2, y * SUB + SUB / 2)
}


fn protect_radius(mask: &mut [bool], width: u32, height: u32, x: u32, y: u32, radius: u32) {
    for dy in 0..=radius * 2 {
        for dx in 0..=radius * 2 {
            let px = x as i32 + dx as i32 - radius as i32;
            let py = y as i32 + dy as i32 - radius as i32;
            if px >= 0 && py >= 0 && px < width as i32 && py < height as i32 {
                mask[(py as u32 * width + px as u32) as usize] = true;
            }
        }
    }
}

