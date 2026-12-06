// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Snapshot conversion. The dynamic simulation is a single generated model record, so the guest
//! state hash, `export-state` and `import-state` all use the same deterministic encoding.

use crate::model::{BuildingState, ResourceState, SimulationState, TrainState, UnitState};
use crate::sim::{Building, Map, Phase, ResourceNode, Sim, TrainItem, Unit};

impl Sim {
    pub fn to_state(&self) -> SimulationState {
        SimulationState {
            seed: self.seed,
            next_id: self.next_id,
            gold: self.gold,
            oil: self.oil,
            phase: self.phase.code(),
            wave: self.wave,
            next_wave_tick: self.next_wave_tick,
            map_width: self.map.width,
            map_height: self.map.height,
            terrain: self.map.terrain.clone(),
            explored: self.explored.clone(),
            units: self
                .units
                .values()
                .map(|u| UnitState {
                    id: u.id,
                    kind: u.kind.clone(),
                    owner: u.owner,
                    x: u.x,
                    y: u.y,
                    hp: u.hp,
                    state: u.state,
                    target_id: u.target,
                    resource_id: u.resource,
                    path: u.path.clone(),
                    dest_x: u.dest_x,
                    dest_y: u.dest_y,
                    cooldown_until: u.cooldown_until,
                    carry_kind: u.carry_kind,
                    carry_amount: u.carry_amount,
                    gather_until: u.gather_until,
                    resume_harvest: u.resume_harvest,
                    builder_target: u.builder_target,
                })
                .collect(),
            buildings: self
                .buildings
                .values()
                .map(|b| BuildingState {
                    id: b.id,
                    kind: b.kind.clone(),
                    owner: b.owner,
                    x: b.x,
                    y: b.y,
                    hp: b.hp,
                    complete: b.complete,
                    progress: b.progress,
                    build_total: b.build_total,
                    builder_id: b.builder,
                    train: b
                        .train
                        .iter()
                        .map(|t| TrainState {
                            unit_kind: t.unit_kind.clone(),
                            remaining_ticks: t.remaining,
                            total_ticks: t.total,
                        })
                        .collect(),
                    rally_x: b.rally_x,
                    rally_y: b.rally_y,
                    pump_until: b.pump_until,
                    cooldown_until: b.cooldown_until,
                })
                .collect(),
            resources: self
                .resources
                .values()
                .map(|r| ResourceState {
                    id: r.id,
                    kind: r.kind,
                    x: r.x,
                    y: r.y,
                    amount: r.amount,
                    max_amount: r.max_amount,
                })
                .collect(),
        }
    }

    pub fn restore_state(&mut self, state: &SimulationState) -> Result<(), String> {
        let width = state.map_width;
        let height = state.map_height;
        if width == 0 || height == 0 {
            return Err("Snapshot has an empty map.".to_string());
        }
        let len = (width * height) as usize;
        if state.terrain.len() != len || state.explored.len() != len {
            return Err("Snapshot map layers do not match its dimensions.".to_string());
        }
        if !state.terrain.iter().all(|t| *t <= 4) {
            return Err("Snapshot contains an unknown terrain code.".to_string());
        }

        let mut units = std::collections::BTreeMap::new();
        for u in &state.units {
            if !self.unit_defs.contains_key(&u.kind) {
                return Err(format!("Snapshot uses unknown unit type '{}'.", u.kind));
            }
            if u.path.iter().any(|p| *p as usize >= len) {
                return Err("Snapshot contains a path outside the map.".to_string());
            }
            units.insert(
                u.id,
                Unit {
                    id: u.id,
                    kind: u.kind.clone(),
                    owner: u.owner,
                    x: u.x,
                    y: u.y,
                    hp: u.hp,
                    state: u.state,
                    target: u.target_id,
                    resource: u.resource_id,
                    path: u.path.clone(),
                    dest_x: u.dest_x,
                    dest_y: u.dest_y,
                    cooldown_until: u.cooldown_until,
                    carry_kind: u.carry_kind,
                    carry_amount: u.carry_amount,
                    gather_until: u.gather_until,
                    resume_harvest: u.resume_harvest,
                    builder_target: u.builder_target,
                },
            );
        }

        let mut buildings = std::collections::BTreeMap::new();
        for b in &state.buildings {
            if !self.building_defs.contains_key(&b.kind) {
                return Err(format!("Snapshot uses unknown building type '{}'.", b.kind));
            }
            buildings.insert(
                b.id,
                Building {
                    id: b.id,
                    kind: b.kind.clone(),
                    owner: b.owner,
                    x: b.x,
                    y: b.y,
                    hp: b.hp,
                    complete: b.complete,
                    progress: b.progress,
                    build_total: b.build_total,
                    builder: b.builder_id,
                    train: b
                        .train
                        .iter()
                        .map(|t| TrainItem {
                            unit_kind: t.unit_kind.clone(),
                            remaining: t.remaining_ticks,
                            total: t.total_ticks,
                        })
                        .collect(),
                    rally_x: b.rally_x,
                    rally_y: b.rally_y,
                    pump_until: b.pump_until,
                    cooldown_until: b.cooldown_until,
                },
            );
        }

        let mut resources = std::collections::BTreeMap::new();
        for r in &state.resources {
            resources.insert(
                r.id,
                ResourceNode {
                    id: r.id,
                    kind: r.kind,
                    x: r.x,
                    y: r.y,
                    amount: r.amount,
                    max_amount: r.max_amount,
                },
            );
        }

        self.seed = state.seed;
        self.next_id = state.next_id;
        self.gold = state.gold;
        self.oil = state.oil;
        self.phase = Phase::from_code(state.phase);
        self.wave = state.wave;
        self.next_wave_tick = state.next_wave_tick;
        self.map = Map {
            width,
            height,
            terrain: state.terrain.clone(),
        };
        self.explored = state.explored.clone();
        self.units = units;
        self.buildings = buildings;
        self.resources = resources;
        self.effects.clear();
        self.genesis = true;
        self.balance_loaded = true;
        self.action_message = "Session restored from snapshot.".to_string();
        if self.next_id == 0 {
            self.next_id = 1;
        }
        Ok(())
    }

}

