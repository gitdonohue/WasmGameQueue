// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! The presentation view. The client draws this; it contains no game rules.

use crate::model::{
    BuildingView, EffectView, GameView, ResourceView, TileView, TrainSlotView, UnitView,
};
use crate::sim::{
    Sim, KIND_GOLD, KIND_OIL, PLAYER, STATE_ATTACK, STATE_ATTACK_MOVE, STATE_BUILD,
    STATE_GATHER, STATE_HARVEST, STATE_IDLE, STATE_MOVE, STATE_RETURN, SUB,
};

impl Sim {
    pub fn build_view(&self) -> GameView {
        let visible = self.visible_mask();
        let mut tiles = Vec::with_capacity(self.map.terrain.len());
        for (i, terrain) in self.map.terrain.iter().enumerate() {
            tiles.push(TileView {
                terrain: *terrain,
                visible: visible.get(i).copied().unwrap_or(false),
                explored: self.explored.get(i).copied().unwrap_or(false),
            });
        }

        let mut units = Vec::new();
        for u in self.units.values().filter(|u| u.hp > 0) {
            let (tx, ty) = u.tile();
            let tile_idx = self.map.idx(tx.min(self.map.width - 1), ty.min(self.map.height - 1));
            let shown = u.owner == PLAYER || visible.get(tile_idx as usize).copied().unwrap_or(false);
            if !shown {
                continue;
            }
            let (name, icon) = self
                .unit_def(&u.kind)
                .map(|d| (d.name.clone(), d.icon.clone()))
                .unwrap_or_else(|| (u.kind.clone(), "?".to_string()));
            let (state, activity) = unit_state_text(self, u);
            units.push(UnitView {
                id: u.id,
                kind: u.kind.clone(),
                name,
                icon,
                owner: u.owner,
                x: u.x as f64 / SUB as f64,
                y: u.y as f64 / SUB as f64,
                hp: u.hp,
                max_hp: self.unit_max_hp(&u.kind),
                state: state.to_string(),
                activity,
                carrying_kind: match u.carry_kind {
                    KIND_GOLD => "gold".to_string(),
                    KIND_OIL => "oil".to_string(),
                    _ => "none".to_string(),
                },
                carrying: u.carry_amount,
            });
        }
        units.sort_by_key(|u| u.id);

        let mut buildings = Vec::new();
        for b in self.buildings.values().filter(|b| b.hp > 0) {
            let (bx, by, bw, bh) = b.footprint(&self.building_defs);
            let shown = b.owner == PLAYER
                || (by..by + bh).any(|y| {
                    (bx..bx + bw).any(|x| {
                        x < self.map.width
                            && y < self.map.height
                            && visible
                                .get(self.map.idx(x, y) as usize)
                                .copied()
                                .unwrap_or(false)
                    })
                });
            if !shown {
                continue;
            }
            let def = self.building_def(&b.kind);
            let (name, icon) = def
                .map(|d| (d.name.clone(), d.icon.clone()))
                .unwrap_or_else(|| (b.kind.clone(), "?".to_string()));
            let label = def
                .map(|d| d.width.max(1))
                .unwrap_or(1);
            let _ = label;
            let train = b
                .train
                .iter()
                .map(|t| {
                    let unit_name = self
                        .unit_def(&t.unit_kind)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| t.unit_kind.clone());
                    let icon = self
                        .unit_def(&t.unit_kind)
                        .map(|d| d.icon.clone())
                        .unwrap_or_else(|| "?".to_string());
                    TrainSlotView {
                        unit_kind: t.unit_kind.clone(),
                        name: unit_name,
                        icon,
                        remaining_ticks: t.remaining,
                        total_ticks: t.total.max(1),
                        progress_percent: if t.total == 0 {
                            100
                        } else {
                            ((t.total - t.remaining) as f64 / t.total as f64 * 100.0) as u32
                        },
                    }
                })
                .collect();
            buildings.push(BuildingView {
                id: b.id,
                kind: b.kind.clone(),
                name,
                icon,
                owner: b.owner,
                x: b.x,
                y: b.y,
                width: bw,
                height: bh,
                hp: b.hp,
                max_hp: self.building_max_hp(&b.kind),
                complete: b.complete,
                construction_progress: if b.build_total == 0 {
                    100
                } else {
                    (b.progress as f64 / b.build_total as f64 * 100.0) as u32
                },
                train,
                rally_x: b.rally_x,
                rally_y: b.rally_y,
            });
        }
        buildings.sort_by_key(|b| b.id);

        let mut resources = Vec::new();
        for r in self.resources.values().filter(|r| r.amount > 0) {
            if r.x >= self.map.width || r.y >= self.map.height {
                continue;
            }
            if !self
                .explored
                .get(self.map.idx(r.x, r.y) as usize)
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            resources.push(ResourceView {
                id: r.id,
                kind: if r.kind == KIND_GOLD { "gold".to_string() } else { "oil".to_string() },
                x: r.x,
                y: r.y,
                amount: r.amount,
                max_amount: r.max_amount.max(1),
                has_derrick: self.has_derrick(r.id),
            });
        }
        resources.sort_by_key(|r| r.id);

        let effects = self
            .effects
            .iter()
            .filter(|e| self.tick <= e.until)
            .map(|e| EffectView {
                kind: e.kind.clone(),
                x: e.x,
                y: e.y,
                x2: e.x2,
                y2: e.y2,
                until: e.until,
            })
            .collect();

        let player_hq = self.player_hq();
        let enemy_hq = self.enemy_hq();
        let player_hq_hp = player_hq.map(|b| b.hp).unwrap_or(0);
        let player_hq_max = player_hq.map(|b| self.building_max_hp(&b.kind)).unwrap_or(0);
        let enemy_hq_hp = enemy_hq.map(|b| b.hp).unwrap_or(0);
        let enemy_hq_max = enemy_hq.map(|b| self.building_max_hp(&b.kind)).unwrap_or(0);
        let unit_count = self.units.values().filter(|u| u.owner == PLAYER && u.hp > 0).count() as u32;
        let worker_count = self
            .units
            .values()
            .filter(|u| u.owner == PLAYER && u.hp > 0 && u.kind == "worker")
            .count() as u32;
        let building_count = self
            .buildings
            .values()
            .filter(|b| b.owner == PLAYER && b.hp > 0)
            .count() as u32;

        GameView {
            tick: self.tick,
            phase: self.phase.as_str().to_string(),
            gold: self.gold,
            oil: self.oil,
            supply_used: self.supply_used(),
            supply_cap: self.supply_cap(),
            map_width: self.map.width,
            map_height: self.map.height,
            wave: self.wave,
            next_wave_tick: if self.phase == crate::sim::Phase::Playing
                && self.balance.wave_interval_ticks > 0
            {
                Some(self.next_wave_tick)
            } else {
                None
            },
            wave_interval_ticks: self.balance.wave_interval_ticks,
            player_hq_hp,
            player_hq_max_hp: player_hq_max,
            enemy_hq_hp,
            enemy_hq_max_hp: enemy_hq_max,
            unit_count,
            army_count: unit_count.saturating_sub(worker_count),
            worker_count,
            building_count,
            action_message: self.action_message.clone(),
            units,
            buildings,
            resources,
            tiles,
            effects,
            unit_types: self.unit_defs.values().cloned().collect(),
            building_types: self.building_defs.values().cloned().collect(),
        }
    }
}

fn unit_state_text(sim: &Sim, u: &crate::sim::Unit) -> (&'static str, String) {
    match u.state {
        STATE_IDLE => (
            "idle",
            if u.carry_amount > 0 {
                format!("Carrying {} gold", u.carry_amount)
            } else {
                "Standing by".to_string()
            },
        ),
        STATE_MOVE => ("moving", format!("Moving to ({}, {})", u.dest_x, u.dest_y)),
        STATE_ATTACK_MOVE => (
            "moving",
            format!("Attack-moving to ({}, {})", u.dest_x, u.dest_y),
        ),
        STATE_ATTACK => {
            let name = sim
                .units
                .get(&u.target)
                .map(|t| format!("#{}", t.id))
                .or_else(|| sim.buildings.get(&u.target).map(|t| format!("#{}", t.id)))
                .unwrap_or_else(|| "target".to_string());
            ("attacking", format!("Engaging {name}"))
        }
        STATE_HARVEST => ("harvesting", "Heading to the gold field".to_string()),
        STATE_GATHER => ("harvesting", "Filling cargo".to_string()),
        STATE_RETURN => ("returning", format!("Delivering {} gold", u.carry_amount)),
        STATE_BUILD => ("building", "Constructing a building".to_string()),
        _ => ("idle", "Standing by".to_string()),
    }
}

