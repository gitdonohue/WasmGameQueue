// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Player orders. Every rule is validated in the guest; a rejected order changes no state.

use wasm_game_queue_guest::{reject, types::{DomainEvent, DomainRejection}};

use crate::model::{BuildOrder, CancelProduction, HarvestOrder, MoveOrder, TrainOrder};
use crate::path;
use crate::sim::{
    alloc_id, pack, Building, Sim, TrainItem, ENEMY, KIND_GOLD, PLAYER, STATE_ATTACK,
    STATE_ATTACK_MOVE, STATE_BUILD, STATE_HARVEST, STATE_IDLE, STATE_MOVE,
};

impl Sim {
    fn finish_message(&mut self, message: String) -> Vec<DomainEvent> {
        self.action_message = message;
        Vec::new()
    }

    fn player_unit(&self, id: u32) -> Option<&crate::sim::Unit> {
        self.units
            .get(&id)
            .filter(|u| u.owner == PLAYER && u.hp > 0)
    }

    fn move_unit_to_tile(&mut self, id: u32, tx: u32, ty: u32) -> bool {
        let width = self.map.width;
        let height = self.map.height;
        let blocked = self.blocked();
        let target = if tx >= width || ty >= height {
            return false;
        } else {
            let idx = ty * width + tx;
            if blocked[idx as usize] {
                path::nearest_open(&blocked, width, height, idx)
            } else {
                Some(idx)
            }
        };
        let Some(target) = target else {
            return false;
        };
        let start = {
            let Some(u) = self.units.get(&id) else {
                return false;
            };
            let (ux, uy) = u.tile();
            uy * width + ux
        };
        let nav = path::find_path(&blocked, width, height, start, target);
        let Some(u) = self.units.get_mut(&id) else {
            return false;
        };
        u.path = nav.unwrap_or_default();
        let (dx, dy) = (target % width, target / width);
        u.dest_x = dx;
        u.dest_y = dy;
        u.target = 0;
        u.resource = 0;
        u.builder_target = 0;
        true
    }

    pub fn order_move(&mut self, order: MoveOrder) -> Result<Vec<DomainEvent>, DomainRejection> {
        let mut moved = 0;
        for id in order.unit_ids {
            if self.player_unit(id).is_none() {
                continue;
            }
            if self.move_unit_to_tile(id, order.x, order.y) {
                if let Some(u) = self.units.get_mut(&id) {
                    u.state = STATE_MOVE;
                    u.gather_until = 0;
                }
                moved += 1;
            }
        }
        if moved == 0 {
            return Err(reject("NoUnitsMoved", "No selected unit could reach that position."));
        }
        Ok(self.finish_message(format!("{moved} unit(s) moving.")))
    }

    pub fn order_attack(&mut self, unit_ids: &[u32], target_id: u32) -> Result<Vec<DomainEvent>, DomainRejection> {
        if !self.entity_alive(target_id) {
            return Err(reject("NoSuchTarget", "That target no longer exists."));
        }
        let mut ordered = 0;
        for id in unit_ids {
            let can_attack = self
                .player_unit(*id)
                .and_then(|u| self.unit_def(&u.kind).map(|d| d.can_attack))
                .unwrap_or(false);
            if !can_attack {
                continue;
            }
            if !self.target_enemy(PLAYER, target_id) {
                return Err(reject("NotAnEnemy", "That target is not hostile."));
            }
            if let Some(u) = self.units.get_mut(id) {
                u.state = STATE_ATTACK;
                u.target = target_id;
                u.path.clear();
                u.resource = 0;
                u.builder_target = 0;
                u.gather_until = 0;
            }
            ordered += 1;
        }
        if ordered == 0 {
            return Err(reject("NoAttackers", "No selected unit has a weapon."));
        }
        Ok(self.finish_message(format!("{ordered} unit(s) attacking #{target_id}.")))
    }

    pub fn order_attack_move(
        &mut self,
        unit_ids: &[u32],
        x: u32,
        y: u32,
    ) -> Result<Vec<DomainEvent>, DomainRejection> {
        if x >= self.map.width || y >= self.map.height {
            return Err(reject("OutsideMap", "That position is outside the map."));
        }
        let mut ordered = 0;
        for id in unit_ids {
            let Some(unit) = self.player_unit(*id) else {
                continue;
            };
            let is_combat = self.unit_def(&unit.kind).is_some_and(|d| d.can_attack);
            if !is_combat {
                continue;
            }
            if self.move_unit_to_tile(*id, x, y) {
                if let Some(u) = self.units.get_mut(id) {
                    u.state = STATE_ATTACK_MOVE;
                }
                ordered += 1;
            }
        }
        if ordered == 0 {
            return Err(reject("NoAttackers", "No selected combat unit could attack-move there."));
        }
        Ok(self.finish_message(format!("{ordered} unit(s) attack-moving.")))
    }

    pub fn order_harvest(&mut self, order: HarvestOrder) -> Result<Vec<DomainEvent>, DomainRejection> {
        let Some(resource) = self.resources.get(&order.resource_id) else {
            return Err(reject("NoSuchResource", "That resource field no longer exists."));
        };
        if resource.kind != KIND_GOLD {
            return Err(reject(
                "NeedsDerrick",
                "Gold is mined by workers. Oil fields need an oil derrick.",
            ));
        }
        if resource.amount == 0 {
            return Err(reject("ResourceDepleted", "That gold field is exhausted."));
        }
        let (rx, ry) = (resource.x, resource.y);
        let mut ordered = 0;
        for id in order.unit_ids {
            let can_harvest = self
                .player_unit(id)
                .and_then(|u| self.unit_def(&u.kind).map(|d| d.can_harvest))
                .unwrap_or(false);
            if !can_harvest {
                continue;
            }
            if let Some(u) = self.units.get_mut(&id) {
                u.state = STATE_HARVEST;
                u.resource = order.resource_id;
                u.target = 0;
                u.builder_target = 0;
                u.resume_harvest = true;
                u.gather_until = 0;
                u.path.clear();
            }
            let _ = self.repath_to_resource(id, rx, ry);
            ordered += 1;
        }
        if ordered == 0 {
            return Err(reject("NoWorkers", "No selected unit can mine gold."));
        }
        Ok(self.finish_message(format!("{ordered} worker(s) heading to the gold field.")))
    }

    pub fn order_build(&mut self, order: BuildOrder) -> Result<Vec<DomainEvent>, DomainRejection> {
        let Some(worker) = self.player_unit(order.worker_id).cloned() else {
            return Err(reject("NoWorker", "Select one of your workers first."));
        };
        let can_build = self
            .unit_def(&worker.kind)
            .is_some_and(|d| d.can_build);
        if !can_build {
            return Err(reject("CannotBuild", "That unit cannot construct buildings."));
        }
        let Some(def) = self.building_defs.get(&order.building_id).cloned() else {
            return Err(reject("UnknownBuilding", "Unknown building type."));
        };
        if !def.buildable {
            return Err(reject("NotBuildable", "That building cannot be constructed here."));
        }
        if self.gold < def.cost_gold {
            return Err(reject(
                "InsufficientGold",
                format!("Need {} gold, have {}.", def.cost_gold, self.gold),
            ));
        }
        if self.oil < def.cost_oil {
            return Err(reject(
                "InsufficientOil",
                format!("Need {} oil, have {}.", def.cost_oil, self.oil),
            ));
        }
        self.can_place(&def, order.x, order.y, true)
            .map_err(|e| reject("InvalidPlacement", e))?;

        self.gold -= def.cost_gold;
        self.oil -= def.cost_oil;
        let id = alloc_id(self);
        let max_hp = def.hp.max(1);
        self.buildings.insert(
            id,
            Building {
                id,
                kind: order.building_id.clone(),
                owner: PLAYER,
                x: order.x,
                y: order.y,
                hp: (max_hp * 25 / 100).max(1),
                complete: false,
                progress: 0,
                build_total: def.build_ticks.max(1),
                builder: order.worker_id,
                train: Vec::new(),
                rally_x: order.x,
                rally_y: order.y + def.height.max(1),
                pump_until: 0,
                cooldown_until: 0,
            },
        );
        if let Some(u) = self.units.get_mut(&order.worker_id) {
            u.state = STATE_BUILD;
            u.builder_target = id;
            u.target = 0;
            u.resource = 0;
            u.gather_until = 0;
            u.path.clear();
        }
        let _ = self.repath_to_footprint(order.worker_id, order.x, order.y, def.width.max(1), def.height.max(1));
        Ok(self.finish_message(format!(
            "Building {} started. {} gold, {} oil spent.",
            def.name, def.cost_gold, def.cost_oil
        )))
    }

    pub fn order_train(&mut self, order: TrainOrder) -> Result<Vec<DomainEvent>, DomainRejection> {
        let Some(building) = self.buildings.get(&order.building_id) else {
            return Err(reject("NoSuchBuilding", "That building no longer exists."));
        };
        if building.owner != PLAYER || !building.complete || building.hp == 0 {
            return Err(reject("NotReady", "That building is not operational."));
        }
        let Some(bdef) = self.building_defs.get(&building.kind).cloned() else {
            return Err(reject("UnknownBuilding", "Unknown building."));
        };
        if !bdef.produces.iter().any(|p| p == &order.unit_id) {
            return Err(reject("CannotTrain", "That building cannot train this unit."));
        }
        let Some(udef) = self.unit_defs.get(&order.unit_id).cloned() else {
            return Err(reject("UnknownUnit", "Unknown unit type."));
        };
        let count = order.count.unwrap_or(1).clamp(1, 5);
        let total_gold = udef.cost_gold.saturating_mul(count);
        let total_oil = udef.cost_oil.saturating_mul(count);
        if self.gold < total_gold {
            return Err(reject(
                "InsufficientGold",
                format!("Need {total_gold} gold, have {}.", self.gold),
            ));
        }
        if self.oil < total_oil {
            return Err(reject(
                "InsufficientOil",
                format!("Need {total_oil} oil, have {}.", self.oil),
            ));
        }
        let projected_supply = self
            .supply_used()
            .saturating_add(self.supply_queued())
            .saturating_add(udef.supply.saturating_mul(count));
        if projected_supply > self.supply_cap() {
            return Err(reject(
                "NoSupply",
                format!(
                    "Not enough supply: {} used of {}.",
                    self.supply_used().saturating_add(self.supply_queued()),
                    self.supply_cap()
                ),
            ));
        }
        self.gold -= total_gold;
        self.oil -= total_oil;
        if let Some(b) = self.buildings.get_mut(&order.building_id) {
            for _ in 0..count {
                b.train.push(TrainItem {
                    unit_kind: order.unit_id.clone(),
                    remaining: udef.train_ticks.max(1),
                    total: udef.train_ticks.max(1),
                });
            }
        }
        Ok(self.finish_message(format!(
            "Queued {}x {} at {}.",
            count, udef.name, bdef.name
        )))
    }

    pub fn order_cancel_production(
        &mut self,
        order: CancelProduction,
    ) -> Result<Vec<DomainEvent>, DomainRejection> {
        let Some(building) = self.buildings.get(&order.building_id) else {
            return Err(reject("NoSuchBuilding", "That building no longer exists."));
        };
        if building.owner != PLAYER || building.train.is_empty() {
            return Err(reject("NothingQueued", "That building has no production queued."));
        }
        let slot = order
            .slot
            .map(|s| s as usize)
            .unwrap_or(building.train.len() - 1);
        if slot >= building.train.len() {
            return Err(reject("BadSlot", "That production slot does not exist."));
        }
        let item = {
            let b = self.buildings.get_mut(&order.building_id).unwrap();
            b.train.remove(slot)
        };
        if let Some(def) = self.unit_defs.get(&item.unit_kind).cloned() {
            self.gold = self.gold.saturating_add(def.cost_gold);
            self.oil = self.oil.saturating_add(def.cost_oil);
        }
        Ok(self.finish_message("Production cancelled; resources refunded.".to_string()))
    }

    pub fn order_stop(&mut self, unit_ids: &[u32]) -> Result<Vec<DomainEvent>, DomainRejection> {
        let mut stopped = 0;
        for id in unit_ids {
            if self.player_unit(*id).is_none() {
                continue;
            }
            if let Some(u) = self.units.get_mut(id) {
                u.state = STATE_IDLE;
                u.target = 0;
                u.resource = 0;
                u.builder_target = 0;
                u.path.clear();
                u.gather_until = 0;
                u.resume_harvest = false;
            }
            stopped += 1;
        }
        if stopped == 0 {
            return Err(reject("NoUnits", "No selected units belong to you."));
        }
        Ok(self.finish_message(format!("{stopped} unit(s) standing by.")))
    }

    pub fn order_rally(&mut self, building_id: u32, x: u32, y: u32) -> Result<Vec<DomainEvent>, DomainRejection> {
        if x >= self.map.width || y >= self.map.height {
            return Err(reject("OutsideMap", "That rally point is outside the map."));
        }
        let Some(b) = self.buildings.get_mut(&building_id) else {
            return Err(reject("NoSuchBuilding", "That building no longer exists."));
        };
        if b.owner != PLAYER {
            return Err(reject("NotYours", "That building is not yours."));
        }
        b.rally_x = x;
        b.rally_y = y;
        Ok(self.finish_message(format!("Rally point set to ({x}, {y}).")))
    }

    pub(crate) fn repath_to_resource(&mut self, id: u32, rx: u32, ry: u32) -> bool {
        let Some(unit) = self.units.get(&id) else {
            return false;
        };
        let (ux, uy) = unit.tile();
        let width = self.map.width;
        let height = self.map.height;
        let blocked = self.blocked();
        let start = uy * width + ux;
        let target = ry * width + rx;
        if !blocked[target as usize] {
            if let Some(path) = path::find_path(&blocked, width, height, start, target) {
                if let Some(u) = self.units.get_mut(&id) {
                    u.path = path;
                    return true;
                }
            }
        }
        if let Some((_, path)) = path::approach_footprint(&blocked, width, height, start, rx, ry, 1, 1) {
            if let Some(u) = self.units.get_mut(&id) {
                u.path = path;
                return true;
            }
        }
        false
    }

    pub(crate) fn repath_to_footprint(
        &mut self,
        id: u32,
        fx: u32,
        fy: u32,
        fw: u32,
        fh: u32,
    ) -> bool {
        let Some(unit) = self.units.get(&id) else {
            return false;
        };
        let (ux, uy) = unit.tile();
        let width = self.map.width;
        let height = self.map.height;
        let blocked = self.blocked();
        let start = uy * width + ux;
        if let Some((_, path)) =
            path::approach_footprint(&blocked, width, height, start, fx, fy, fw, fh)
        {
            if let Some(u) = self.units.get_mut(&id) {
                u.path = path;
                return true;
            }
        }
        false
    }

    pub(crate) fn repath_to_depot(&mut self, id: u32, depot_id: u32) -> bool {
        let Some(b) = self.buildings.get(&depot_id) else {
            return false;
        };
        let (bx, by, bw, bh) = b.footprint(&self.building_defs);
        self.repath_to_footprint(id, bx, by, bw, bh)
    }

    pub(crate) fn nearest_player_depot_to(&self, x: u32, y: u32) -> Option<u32> {
        self.buildings
            .values()
            .filter(|b| {
                b.owner == PLAYER
                    && b.hp > 0
                    && b.complete
                    && self.building_def(&b.kind).is_some_and(|d| d.is_depot)
            })
            .map(|b| {
                let (cx, cy) = b.center(&self.building_defs);
                (crate::sim::distance_sq(x, y, cx, cy), b.id)
            })
            .min()
            .map(|(_, id)| id)
    }

    #[allow(dead_code)]
    pub(crate) fn pack_tile(&self, x: u32, y: u32) -> u32 {
        pack(self.map.width, x, y)
    }

    #[allow(dead_code)]
    pub(crate) fn enemy_owner() -> u32 {
        ENEMY
    }
}


