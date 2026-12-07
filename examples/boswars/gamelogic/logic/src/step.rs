// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Deterministic autonomous stepping: waves, construction, production, movement, harvesting and
//! combat. `compute_schedule` tells the host exactly when the next call is needed.

use wasm_game_queue_guest::types::{DomainEvent, EventSchedule};

use crate::model::{ConstructionComplete, Deposit, Event, UnitReady, Wave};
use crate::path;
use crate::sim::{
    distance, distance_sq, distance_to_footprint, Effect, Phase, Sim, Unit, ENEMY, KIND_GOLD,
    KIND_OIL, PLAYER, STATE_ATTACK, STATE_ATTACK_MOVE, STATE_BUILD, STATE_GATHER,
    STATE_HARVEST, STATE_IDLE, STATE_MOVE, STATE_RETURN, SUB,
};

impl Sim {
    pub fn compute_schedule(&self, tick: u64) -> EventSchedule {
        if self.phase != Phase::Playing {
            return EventSchedule::NoneScheduled;
        }
        let mut next: Option<u64> = None;
        let mut push = |value: u64| {
            let value = value.max(tick.saturating_add(1));
            next = Some(next.map_or(value, |n| n.min(value)));
        };

        if self.next_wave_tick > tick && self.balance.wave_interval_ticks > 0 {
            push(self.next_wave_tick);
        }

        for u in self.units.values() {
            if u.hp == 0 || u.owner != PLAYER && u.owner != ENEMY {
                continue;
            }
            match u.state {
                STATE_MOVE | STATE_ATTACK_MOVE | STATE_BUILD | STATE_HARVEST | STATE_RETURN => push(tick + 1),
                STATE_GATHER => push(if u.gather_until > tick { u.gather_until } else { tick + 1 }),
                STATE_ATTACK => {
                    if !self.entity_alive(u.target) {
                        push(tick + 1);
                    } else if let Some((tx, ty)) = self.entity_position(u.target) {
                        let in_range = self.entity_in_range(u, u.target, tx, ty);
                        push(if in_range {
                            if u.cooldown_until > tick { u.cooldown_until } else { tick + 1 }
                        } else {
                            tick + 1
                        });
                    } else {
                        push(tick + 1);
                    }
                }
                STATE_IDLE => {
                    // An idle combat unit that can already see an enemy must get a chance to engage.
                    let sees_enemy = self.unit_def(&u.kind).is_some_and(|d| {
                        d.can_attack
                            && self
                                .find_enemy_near(u.owner, u.x, u.y, d.sight.saturating_mul(SUB))
                                .is_some()
                    });
                    if sees_enemy {
                        push(tick + 1);
                    }
                }
                _ => {}
            }
        }

        for b in self.buildings.values() {
            if b.hp == 0 {
                continue;
            }
            if !b.complete {
                if b.builder != 0
                    && self.units.get(&b.builder).is_some_and(|u| {
                        u.hp > 0 && u.state == STATE_BUILD && u.builder_target == b.id
                    })
                {
                    push(tick + 1);
                }
                continue;
            }
            if !b.train.is_empty() {
                push(tick + 1);
            }
            if let Some(def) = self.building_def(&b.kind) {
                if def.requires_oil_patch {
                    push(if b.pump_until > tick { b.pump_until } else { tick + 1 });
                }
                if def.attack_damage > 0 {
                    let (cx, cy) = b.center(&self.building_defs);
                    if self
                        .find_enemy_near(
                            b.owner,
                            cx,
                            cy,
                            def.attack_range.saturating_add(1),
                        )
                        .is_some()
                    {
                        push(if b.cooldown_until > tick { b.cooldown_until } else { tick + 1 });
                    }
                }
            }
        }

        match next {
            Some(n) => EventSchedule::AfterTicks(n.saturating_sub(tick).max(1)),
            None => EventSchedule::NoneScheduled,
        }
    }

    pub fn step(&mut self, tick: u64) -> Vec<DomainEvent> {
        let mut events = Vec::new();
        self.tick = tick;
        self.last_tick_stepped = tick;
        self.effects.retain(|e| e.until >= tick);
        if self.phase != Phase::Playing {
            return events;
        }

        self.process_waves(&mut events);
        self.process_derricks(&mut events);
        self.process_buildings(&mut events);
        self.process_units(&mut events);
        self.cleanup_dead(&mut events);
        self.update_explored();
        events
    }

    fn process_waves(&mut self, events: &mut Vec<DomainEvent>) {
        let interval = self.balance.wave_interval_ticks;
        if interval == 0 || self.balance.first_wave_tick == 0 {
            return;
        }
        if self.next_wave_tick == 0 {
            self.next_wave_tick = self.balance.first_wave_tick;
        }
        if self.tick < self.next_wave_tick {
            return;
        }
        let Some((hx, hy)) = self.enemy_hq().map(|b| b.center(&self.building_defs)) else {
            return;
        };
        let Some(player_hq) = self.player_hq().map(|b| b.center(&self.building_defs)) else {
            return;
        };
        self.wave = self.wave.saturating_add(1);
        let soldiers = self
            .balance
            .wave_soldiers_base
            .saturating_add(self.wave.saturating_sub(1))
            .min(8);
        let tanks = if self.balance.wave_tanks_every > 0 {
            (self.wave / self.balance.wave_tanks_every).min(4)
        } else {
            0
        };
        let mut spawned = 0u32;
        for i in 0..soldiers {
            let tx = (hx / SUB) as i32 + (i as i32 % 3) - 1;
            let ty = (hy / SUB) as i32 + (i as i32 / 3) + 2;
            if let Some((x, y)) = self.spawn_tile_near(tx.max(0) as u32, ty.max(0) as u32) {
                if let Some(id) = self.spawn_unit("soldier", ENEMY, x, y) {
                    self.send_to(id, player_hq.0 / SUB, player_hq.1 / SUB, true);
                    spawned += 1;
                }
            }
        }
        for i in 0..tanks {
            let tx = (hx / SUB) as i32 - 2 - i as i32;
            let ty = (hy / SUB) as i32 + 1;
            if let Some((x, y)) = self.spawn_tile_near(tx.max(0) as u32, ty.max(0) as u32) {
                if let Some(id) = self.spawn_unit("tank", ENEMY, x, y) {
                    self.send_to(id, player_hq.0 / SUB, player_hq.1 / SUB, true);
                    spawned += 1;
                }
            }
        }
        if spawned > 0 {
            events.push(crate::emit(Event::Wave(Wave {
                wave: self.wave,
                count: spawned,
                message: format!(
                    "Enemy wave {} is advancing: {spawned} unit(s)!",
                    self.wave
                ),
            })));
        }
        self.next_wave_tick = self.tick.saturating_add(interval);
    }

    fn process_derricks(&mut self, events: &mut Vec<DomainEvent>) {
        let derricks: Vec<(u32, u32, u32, u32)> = self
            .buildings
            .values()
            .filter(|b| b.hp > 0 && b.complete)
            .filter(|b| self.building_def(&b.kind).is_some_and(|d| d.requires_oil_patch))
            .map(|b| (b.id, b.owner, b.x, b.y))
            .collect();
        for (id, owner, x, y) in derricks {
            let Some(resource_id) = self
                .resources
                .values()
                .find(|r| r.x == x && r.y == y && r.kind == KIND_OIL && r.amount > 0)
                .map(|r| r.id)
            else {
                if let Some(b) = self.buildings.get_mut(&id) {
                    b.pump_until = 0;
                }
                continue;
            };
            let interval = self.balance.pump_interval_ticks.max(1);
            let pump = self.balance.oil_per_pump;
            let mut pump_now = false;
            if let Some(b) = self.buildings.get_mut(&id) {
                if b.pump_until == 0 {
                    b.pump_until = self.tick.saturating_add(interval);
                } else if self.tick >= b.pump_until {
                    b.pump_until = self.tick.saturating_add(interval);
                    pump_now = true;
                }
            }
            if pump_now && pump > 0 {
                let taken = {
                    let r = self.resources.get_mut(&resource_id).unwrap();
                    let taken = r.amount.min(pump);
                    r.amount -= taken;
                    taken
                };
                if taken > 0 {
                    if owner == PLAYER {
                        self.oil = self.oil.saturating_add(taken);
                    }
                    events.push(crate::emit(Event::Deposit(Deposit {
                        resource_kind: KIND_OIL,
                        amount: taken,
                        gold: self.gold,
                        oil: self.oil,
                        x,
                        y,
                        message: format!("Oil derrick pumped {taken} oil."),
                    })));
                }
            }
        }
    }

    fn process_buildings(&mut self, events: &mut Vec<DomainEvent>) {
        let ids: Vec<u32> = self.buildings.keys().copied().collect();
        for id in ids {
            let Some(building) = self.buildings.get(&id).cloned() else {
                continue;
            };
            if building.hp == 0 {
                continue;
            }

            if !building.complete {
                let builder_ok = self.units.get(&building.builder).is_some_and(|u| {
                    u.hp > 0 && u.state == STATE_BUILD && u.builder_target == building.id
                });
                let near = if let Some(worker) = self.units.get(&building.builder) {
                    let (bx, by, bw, bh) = building.footprint(&self.building_defs);
                    distance_to_footprint(worker.x, worker.y, bx, by, bw, bh) <= SUB * 3 / 2
                } else {
                    false
                };
                if builder_ok && near {
                    if let Some(b) = self.buildings.get_mut(&id) {
                        b.progress = b.progress.saturating_add(1).min(b.build_total);
                    }
                    let complete = self
                        .buildings
                        .get(&id)
                        .is_some_and(|b| b.progress >= b.build_total);
                    if complete {
                        let def = self.building_defs.get(&building.kind).cloned();
                        if let Some(b) = self.buildings.get_mut(&id) {
                            b.complete = true;
                            b.hp = def.as_ref().map(|d| d.hp).unwrap_or(b.hp);
                            if def.as_ref().is_some_and(|d| d.requires_oil_patch) {
                                b.pump_until = self.tick.saturating_add(
                                    self.balance.pump_interval_ticks.max(1),
                                );
                            }
                        }
                        if let Some(worker) = self.units.get_mut(&building.builder) {
                            if worker.builder_target == id {
                                worker.state = STATE_IDLE;
                                worker.builder_target = 0;
                            }
                        }
                        events.push(crate::emit(Event::ConstructionComplete(
                            ConstructionComplete {
                                building_id: id,
                                building_kind: building.kind.clone(),
                                x: building.x,
                                y: building.y,
                                message: def
                                    .as_ref()
                                    .map(|d| format!("{} completed.", d.name))
                                    .unwrap_or_else(|| "Construction completed.".to_string()),
                            },
                        )));
                    }
                }
                continue;
            }

            // Production.
            if !building.train.is_empty() {
                let mut pop = false;
                if let Some(b) = self.buildings.get_mut(&id) {
                    if let Some(first) = b.train.first_mut() {
                        first.remaining = first.remaining.saturating_sub(1);
                        if first.remaining == 0 {
                            pop = true;
                        }
                    }
                }
                if pop {
                    let item = {
                        let b = self.buildings.get_mut(&id).unwrap();
                        b.train.remove(0)
                    };
                    let def = self.unit_defs.get(&item.unit_kind).cloned();
                    let (bx, by, bw, bh) = building.footprint(&self.building_defs);
                    let spawn_center = (bx + bw, by + bh);
                    let spawn = self.spawn_tile_near(spawn_center.0, spawn_center.1);
                    if let (Some((sx, sy)), Some(def)) = (spawn, def) {
                        if let Some(unit_id) = self.spawn_unit(&item.unit_kind, building.owner, sx, sy) {
                            if building.rally_x != sx || building.rally_y != sy {
                                self.send_to(unit_id, building.rally_x, building.rally_y, false);
                            }
                            events.push(crate::emit(Event::UnitReady(UnitReady {
                                building_id: id,
                                unit_id: item.unit_kind.clone(),
                                unit_kind: def.name.clone(),
                                entity_id: unit_id,
                                x: sx,
                                y: sy,
                                message: format!("{} ready.", def.name),
                            })));
                        }
                    } else {
                        // No room to deploy: retry on the next tick.
                        if let Some(b) = self.buildings.get_mut(&id) {
                            b.train.insert(0, item);
                            if let Some(first) = b.train.first_mut() {
                                first.remaining = 1;
                            }
                        }
                    }
                }
            }

            // Defensive turrets.
            if let Some(def) = self.building_def(&building.kind).cloned() {
                if def.attack_damage > 0 && building.cooldown_until <= self.tick {
                    let (cx, cy) = building.center(&self.building_defs);
                    if let Some(target) = self.find_enemy_near(
                        building.owner,
                        cx,
                        cy,
                        def.attack_range.saturating_add(SUB),
                    ) {
                        let target_pos = self.entity_position(target);
                        let damage = def.attack_damage;
                        let killed = self
                            .apply_damage(target, damage)
                            .map(|r| r.0)
                            .unwrap_or(false);
                        self.event_combat(id, target, damage, killed, events);
                        let (tx, ty) = target_pos.unwrap_or((cx, cy));
                        self.effects.push(Effect {
                            kind: "shot".to_string(),
                            x: cx as f64 / SUB as f64,
                            y: cy as f64 / SUB as f64,
                            x2: tx as f64 / SUB as f64,
                            y2: ty as f64 / SUB as f64,
                            until: self.tick + 4,
                        });
                        if let Some(b) = self.buildings.get_mut(&id) {
                            b.cooldown_until = self.tick.saturating_add(def.attack_cooldown_ticks.max(1) as u64);
                        }
                    }
                }
            }
        }
    }

    fn process_units(&mut self, events: &mut Vec<DomainEvent>) {
        let ids: Vec<u32> = self.units.keys().copied().collect();
        for id in ids {
            let Some(unit) = self.units.get(&id).cloned() else {
                continue;
            };
            if unit.hp == 0 {
                continue;
            }
            match unit.state {
                STATE_IDLE => {
                    let Some(def) = self.unit_def(&unit.kind).cloned() else {
                        continue;
                    };
                    if def.can_attack {
                        if let Some(target) = self.find_enemy_near(
                            unit.owner,
                            unit.x,
                            unit.y,
                            def.sight.saturating_mul(SUB),
                        ) {
                            if let Some(u) = self.units.get_mut(&id) {
                                u.state = STATE_ATTACK;
                                u.target = target;
                                u.path.clear();
                            }
                        }
                    }
                }
                STATE_MOVE => {
                    let arrived = self.advance_unit(id);
                    if arrived {
                        if let Some(u) = self.units.get_mut(&id) {
                            u.state = STATE_IDLE;
                            u.path.clear();
                        }
                    }
                }
                STATE_ATTACK_MOVE => {
                    let Some(def) = self.unit_def(&unit.kind).cloned() else {
                        continue;
                    };
                    if let Some(target) = self.find_enemy_near(
                        unit.owner,
                        unit.x,
                        unit.y,
                        def.sight.saturating_mul(SUB),
                    ) {
                        if let Some(u) = self.units.get_mut(&id) {
                            u.state = STATE_ATTACK;
                            u.target = target;
                            u.path.clear();
                        }
                        continue;
                    }
                    let arrived = self.advance_unit(id);
                    if arrived {
                        if let Some(u) = self.units.get_mut(&id) {
                            u.state = STATE_IDLE;
                            u.path.clear();
                        }
                    }
                }
                STATE_ATTACK => {
                    self.process_attack(id, events);
                }
                STATE_HARVEST => {
                    self.process_harvest_to_resource(id);
                }
                STATE_GATHER => {
                    self.process_gather(id, events);
                }
                STATE_RETURN => {
                    self.process_return(id, events);
                }
                STATE_BUILD => {
                    let target = self
                        .buildings
                        .get(&unit.builder_target)
                        .filter(|b| b.hp > 0 && !b.complete);
                    if target.is_none() {
                        if let Some(u) = self.units.get_mut(&id) {
                            u.state = STATE_IDLE;
                            u.builder_target = 0;
                            u.path.clear();
                        }
                        continue;
                    }
                    let (bx, by, bw, bh) = target.unwrap().footprint(&self.building_defs);
                    let near = distance_to_footprint(unit.x, unit.y, bx, by, bw, bh) <= SUB * 3 / 2;
                    if !near {
                        if let Some(u) = self.units.get_mut(&id) {
                            if u.path.is_empty() {
                                let _ = self.repath_to_footprint(id, bx, by, bw, bh);
                            }
                        }
                        let _ = self.advance_unit(id);
                    }
                }
                _ => {}
            }
        }
    }

    fn process_attack(&mut self, id: u32, events: &mut Vec<DomainEvent>) {
        let Some(unit) = self.units.get(&id).cloned() else {
            return;
        };
        if !self.entity_alive(unit.target) {
            if let Some(u) = self.units.get_mut(&id) {
                u.state = STATE_IDLE;
                u.target = 0;
                u.path.clear();
            }
            return;
        }
        let Some((tx, ty)) = self.entity_position(unit.target) else {
            return;
        };
        let Some(def) = self.unit_def(&unit.kind).cloned() else {
            return;
        };
        if !def.can_attack {
            return;
        }
        if self.entity_in_range(&unit, unit.target, tx, ty) {
            if let Some(u) = self.units.get_mut(&id) {
                u.path.clear();
            }
            if self.tick >= unit.cooldown_until {
                let damage = def.damage;
                let killed = self
                    .apply_damage(unit.target, damage)
                    .map(|r| r.0)
                    .unwrap_or(false);
                self.event_combat(id, unit.target, damage, killed, events);
                self.effects.push(Effect {
                    kind: "shot".to_string(),
                    x: unit.x as f64 / SUB as f64,
                    y: unit.y as f64 / SUB as f64,
                    x2: tx as f64 / SUB as f64,
                    y2: ty as f64 / SUB as f64,
                    until: self.tick + 4,
                });
                if let Some(u) = self.units.get_mut(&id) {
                    u.cooldown_until = self.tick.saturating_add(def.cooldown_ticks.max(1) as u64);
                    if killed {
                        u.state = STATE_IDLE;
                        u.target = 0;
                    }
                }
            }
            return;
        }
        let path_empty = self.units.get(&id).is_some_and(|u| u.path.is_empty());
        if path_empty {
            self.chase(id, unit.target);
        }
        let _ = self.advance_unit(id);
    }

    fn process_harvest_to_resource(&mut self, id: u32) {
        let Some(unit) = self.units.get(&id).cloned() else {
            return;
        };
        let Some(resource) = self.resources.get(&unit.resource).cloned() else {
            if let Some(u) = self.units.get_mut(&id) {
                u.state = STATE_IDLE;
                u.resource = 0;
                u.path.clear();
            }
            return;
        };
        if resource.amount == 0 {
            if let Some(u) = self.units.get_mut(&id) {
                u.state = if u.carry_amount > 0 { STATE_RETURN } else { STATE_IDLE };
                u.resource = 0;
            }
            return;
        }
        let (rx, ry) = (resource.x, resource.y);
        let cx = rx * SUB + SUB / 2;
        let cy = ry * SUB + SUB / 2;
        if distance(unit.x, unit.y, cx, cy) <= SUB + SUB / 2 {
            if let Some(u) = self.units.get_mut(&id) {
                u.state = STATE_GATHER;
                u.gather_until = self.tick.saturating_add(self.balance.harvest_ticks.max(1) as u64);
                u.path.clear();
            }
            return;
        }
        if unit.path.is_empty() {
            let _ = self.repath_to_resource(id, rx, ry);
        }
        let _ = self.advance_unit(id);
    }

    fn process_gather(&mut self, id: u32, events: &mut Vec<DomainEvent>) {
        let Some(unit) = self.units.get(&id).cloned() else {
            return;
        };
        if self.tick < unit.gather_until {
            return;
        }
        let capacity = self
            .unit_def(&unit.kind)
            .map(|d| d.cargo)
            .unwrap_or(0)
            .saturating_sub(unit.carry_amount);
        let mut taken = 0;
        if capacity > 0 {
            if let Some(resource) = self.resources.get_mut(&unit.resource) {
                taken = resource.amount.min(capacity);
                resource.amount -= taken;
            }
        }
        let depot = self.nearest_player_depot_to(unit.x, unit.y);
        if let Some(u) = self.units.get_mut(&id) {
            u.carry_kind = if u.carry_amount + taken > 0 { KIND_GOLD } else { 0 };
            u.carry_amount = u.carry_amount.saturating_add(taken);
            if let Some(depot_id) = depot {
                u.state = STATE_RETURN;
                u.target = depot_id;
            } else {
                u.state = STATE_IDLE;
            }
            u.path.clear();
        }
        if let Some(depot_id) = depot {
            let _ = self.repath_to_depot(id, depot_id);
        }
        let _ = events;
    }

    fn process_return(&mut self, id: u32, events: &mut Vec<DomainEvent>) {
        let Some(unit) = self.units.get(&id).cloned() else {
            return;
        };
        let depot = self
            .buildings
            .get(&unit.target)
            .filter(|b| b.owner == PLAYER && b.hp > 0 && b.complete)
            .cloned();
        let Some(depot) = depot else {
            let fallback = self.nearest_player_depot_to(unit.x, unit.y);
            if let Some(u) = self.units.get_mut(&id) {
                if let Some(d) = fallback {
                    u.target = d;
                } else {
                    u.state = STATE_IDLE;
                    u.target = 0;
                }
                u.path.clear();
            }
            if let Some(d) = fallback {
                let _ = self.repath_to_depot(id, d);
            }
            return;
        };
        let (bx, by, bw, bh) = depot.footprint(&self.building_defs);
        let near = distance_to_footprint(unit.x, unit.y, bx, by, bw, bh) <= SUB * 3 / 2;
        if near {
            let amount = unit.carry_amount;
            let kind = unit.carry_kind;
            if amount > 0 {
                if kind == KIND_GOLD {
                    self.gold = self.gold.saturating_add(amount);
                } else if kind == KIND_OIL {
                    self.oil = self.oil.saturating_add(amount);
                }
                events.push(crate::emit(Event::Deposit(Deposit {
                    resource_kind: kind,
                    amount,
                    gold: self.gold,
                    oil: self.oil,
                    x: unit.x / SUB,
                    y: unit.y / SUB,
                    message: format!("Delivered {amount} gold. Treasury: {} gold.", self.gold),
                })));
            }
            let resource_alive = self
                .resources
                .get(&unit.resource)
                .is_some_and(|r| r.amount > 0);
            if let Some(u) = self.units.get_mut(&id) {
                u.carry_amount = 0;
                u.carry_kind = 0;
                u.path.clear();
                if resource_alive && unit.resume_harvest {
                    u.state = STATE_HARVEST;
                } else {
                    u.state = STATE_IDLE;
                    u.resource = 0;
                }
            }
            if resource_alive && unit.resume_harvest {
                if let Some(r) = self.resources.get(&unit.resource) {
                    let (rx, ry) = (r.x, r.y);
                    let _ = self.repath_to_resource(id, rx, ry);
                }
            }
        } else {
            if unit.path.is_empty() {
                let _ = self.repath_to_depot(id, depot.id);
            }
            let _ = self.advance_unit(id);
        }
    }

    fn chase(&mut self, id: u32, target: u32) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let (ux, uy) = unit.tile();
        let Some((tx, ty)) = self.entity_position(target) else {
            return;
        };
        let (ttx, tty) = (tx / SUB, ty / SUB);
        let width = self.map.width;
        let height = self.map.height;
        let blocked = self.blocked();
        let start = uy * width + ux;
        if let Some(b) = self.buildings.get(&target) {
            let (bx, by, bw, bh) = b.footprint(&self.building_defs);
            if let Some((_, path)) =
                path::approach_footprint(&blocked, width, height, start, bx, by, bw, bh)
            {
                if let Some(u) = self.units.get_mut(&id) {
                    u.path = path;
                }
            }
            return;
        }
        if ttx < width && tty < height {
            let goal = tty * width + ttx;
            if !blocked[goal as usize] {
                if let Some(path) = path::find_path(&blocked, width, height, start, goal) {
                    if let Some(u) = self.units.get_mut(&id) {
                        u.path = path;
                    }
                }
            }
        }
    }

    fn entity_in_range(&self, unit: &Unit, target_id: u32, tx: u32, ty: u32) -> bool {
        let Some(def) = self.unit_def(&unit.kind) else {
            return false;
        };
        let radius = self.target_radius(target_id);
        distance_sq(unit.x, unit.y, tx, ty) <= (def.range.saturating_add(radius) as u64).pow(2)
    }

    fn send_to(&mut self, id: u32, tx: u32, ty: u32, attack_move: bool) {
        let Some(unit) = self.units.get(&id) else {
            return;
        };
        let (ux, uy) = unit.tile();
        let width = self.map.width;
        let height = self.map.height;
        if tx >= width || ty >= height {
            return;
        }
        let blocked = self.blocked();
        let start = uy * width + ux;
        let goal = ty * width + tx;
        let path = if blocked[goal as usize] {
            path::nearest_open(&blocked, width, height, goal)
                .and_then(|g| path::find_path(&blocked, width, height, start, g))
        } else {
            path::find_path(&blocked, width, height, start, goal)
        };
        if let Some(u) = self.units.get_mut(&id) {
            u.path = path.unwrap_or_default();
            u.dest_x = tx;
            u.dest_y = ty;
            u.state = if attack_move { STATE_ATTACK_MOVE } else { STATE_MOVE };
            u.target = 0;
            u.resource = 0;
        }
    }

    fn advance_unit(&mut self, id: u32) -> bool {
        let width = self.map.width;
        let mut unit = match self.units.get(&id) {
            Some(u) => u.clone(),
            None => return true,
        };
        let Some(def) = self.unit_def(&unit.kind).cloned() else {
            return true;
        };
        let mut remaining = def.speed;
        while remaining > 0 {
            let Some(&waypoint) = unit.path.first() else {
                break;
            };
            let (tx, ty) = (waypoint % width, waypoint / width);
            let cx = tx * SUB + SUB / 2;
            let cy = ty * SUB + SUB / 2;
            let dx = cx as i64 - unit.x as i64;
            let dy = cy as i64 - unit.y as i64;
            let dist = crate::sim::distance(unit.x, unit.y, cx, cy);
            if dist <= remaining {
                unit.x = cx;
                unit.y = cy;
                unit.path.remove(0);
                remaining = remaining.saturating_sub(dist);
            } else if dist > 0 {
                let step = remaining as u64;
                unit.x = (unit.x as i64 + dx * step as i64 / dist as i64) as u32;
                unit.y = (unit.y as i64 + dy * step as i64 / dist as i64) as u32;
                remaining = 0;
            } else {
                unit.path.remove(0);
            }
        }
        let arrived = unit.path.is_empty();
        self.units.insert(id, unit);
        arrived
    }
}



