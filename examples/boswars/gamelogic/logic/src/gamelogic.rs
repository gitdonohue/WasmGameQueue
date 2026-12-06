// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! BosWars game logic component: a deterministic browser RTS on the WasmGameQueue contract.

use std::cell::RefCell;

wit_bindgen::generate!({
    path: "../../../../wit",
    world: "game-component",
    with: { "wasm-game-queue:core/types@0.1.0": wasm_game_queue_guest::types },
});

use exports::wasm_game_queue::core::guest_logic::Guest;
use wasm_game_queue_guest::types::{
    CommandOutcome, ComponentDescriptor, DataLoadMode, DomainCommand, DomainEvent, DomainRejection,
    EventSchedule, LifecycleFailure, LogicalClock, Semver, SessionInit, Sha256Digest,
    StateSnapshot, StaticDataPack, StructuredValue, TickOutcome,
};
use wasm_game_queue_guest::{hash_state, reject};

#[path = "model.generated.rs"]
mod model;
#[path = "orders.rs"]
mod orders;
#[path = "path.rs"]
mod path;
#[path = "sim.rs"]
mod sim;
#[path = "snapshot.rs"]
mod snapshot;
#[path = "step.rs"]
mod step;
#[path = "view.rs"]
mod view;
#[path = "world.rs"]
mod world;

use model::{
    BalanceConfig, BuildingCatalog, Command, Event, GameView, SimulationState, UnitCatalog,
};
use sim::Sim;

pub(crate) fn emit(event: Event) -> DomainEvent {
    DomainEvent {
        event_kind: event.kind().to_string(),
        payload: event.payload(),
    }
}

fn failure(code: &str, message: impl Into<String>) -> LifecycleFailure {
    LifecycleFailure {
        code: code.to_string(),
        message: message.into(),
    }
}

thread_local! {
    static STATE: RefCell<Sim> = RefCell::new(Sim::default());
}

struct BosWarsComponent;

fn apply_balance(sim: &mut Sim, config: BalanceConfig) {
    if let Some(v) = config.starting_gold {
        sim.balance.starting_gold = v;
    }
    if let Some(v) = config.starting_oil {
        sim.balance.starting_oil = v;
    }
    if let Some(v) = config.starting_workers {
        sim.balance.starting_workers = v.min(20);
    }
    if let Some(v) = config.starting_soldiers {
        sim.balance.starting_soldiers = v.min(20);
    }
    if let Some(v) = config.map_width {
        if !sim.genesis {
            sim.balance.map_width = v;
        }
    }
    if let Some(v) = config.map_height {
        if !sim.genesis {
            sim.balance.map_height = v;
        }
    }
    if let Some(v) = config.wave_interval_ticks {
        sim.balance.wave_interval_ticks = v;
    }
    if let Some(v) = config.first_wave_tick {
        sim.balance.first_wave_tick = v;
    }
    if let Some(v) = config.enemy_soldiers {
        sim.balance.enemy_soldiers = v.min(20);
    }
    if let Some(v) = config.enemy_tanks {
        sim.balance.enemy_tanks = v.min(20);
    }
    if let Some(v) = config.enemy_turrets {
        sim.balance.enemy_turrets = v.min(10);
    }
    if let Some(v) = config.pump_interval_ticks {
        sim.balance.pump_interval_ticks = v.max(1);
    }
    if let Some(v) = config.oil_per_pump {
        sim.balance.oil_per_pump = v;
    }
    if let Some(v) = config.player_gold_nodes {
        sim.balance.player_gold_nodes = v.min(8);
    }
    if let Some(v) = config.enemy_gold_nodes {
        sim.balance.enemy_gold_nodes = v.min(8);
    }
    if let Some(v) = config.oil_nodes {
        sim.balance.oil_nodes = v.min(8);
    }
    if let Some(v) = config.harvest_ticks {
        sim.balance.harvest_ticks = v.max(1);
    }
    if let Some(v) = config.wave_soldiers_base {
        sim.balance.wave_soldiers_base = v;
    }
    if let Some(v) = config.wave_tanks_every {
        sim.balance.wave_tanks_every = v;
    }
    sim.balance_loaded = true;
}

fn view_outcome(sim: &mut Sim, now: u64) -> CommandOutcome {
    let view: GameView = sim.build_view();
    CommandOutcome {
        response: view.to_structured_value(),
        events: Vec::new(),
        schedule: sim.compute_schedule(now),
    }
}

impl Guest for BosWarsComponent {
    fn describe() -> ComponentDescriptor {
        ComponentDescriptor {
            game_id: "boswars".to_string(),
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
            let mut sim = Sim::default();
            sim.seed = config.initial_seed.max(1);
            sim.tick = config.clock.tick;
            sim.action_message = "Waiting for the battlefield data...".to_string();
            let schedule = sim.compute_schedule(config.clock.tick);
            *cell.borrow_mut() = sim;
            Ok(schedule)
        })
    }

    fn apply_static_data(
        clock: LogicalClock,
        pack: StaticDataPack,
    ) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.tick = clock.tick;
            match pack.namespace.as_str() {
                "boswars.units" => {
                    let catalog = UnitCatalog::decode(&pack.payload)
                        .map_err(|e| failure("InvalidUnitsPayload", e.to_string()))?;
                    world::merge_unit_defs(
                        &mut sim.unit_defs,
                        catalog.units,
                        pack.mode == DataLoadMode::ReplaceAll,
                    );
                }
                "boswars.buildings" => {
                    let catalog = BuildingCatalog::decode(&pack.payload)
                        .map_err(|e| failure("InvalidBuildingsPayload", e.to_string()))?;
                    world::merge_building_defs(
                        &mut sim.building_defs,
                        catalog.buildings,
                        pack.mode == DataLoadMode::ReplaceAll,
                    );
                }
                "boswars.balance" => {
                    let config = BalanceConfig::decode(&pack.payload)
                        .map_err(|e| failure("InvalidBalancePayload", e.to_string()))?;
                    if pack.mode == DataLoadMode::ReplaceAll {
                        sim.balance = sim::Balance::default();
                    }
                    apply_balance(&mut sim, config);
                }
                other => {
                    return Err(failure(
                        "UnknownStaticDataNamespace",
                        format!("Unrecognized static data namespace '{other}'."),
                    ));
                }
            }
            sim.maybe_genesis();
            Ok(sim.compute_schedule(clock.tick))
        })
    }

    fn remove_static_data(
        clock: LogicalClock,
        namespace: String,
    ) -> Result<EventSchedule, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.tick = clock.tick;
            match namespace.as_str() {
                "boswars.units" => sim.unit_defs.clear(),
                "boswars.buildings" => sim.building_defs.clear(),
                "boswars.balance" => sim.balance_loaded = false,
                _ => {}
            }
            Ok(sim.compute_schedule(clock.tick))
        })
    }

    fn step_next_event(tick: u64) -> Result<TickOutcome, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            let events = sim.step(tick);
            let schedule = sim.compute_schedule(tick);
            Ok(TickOutcome { events, schedule })
        })
    }

    fn apply_command(cmd: DomainCommand) -> Result<CommandOutcome, DomainRejection> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            let now = cmd.clock.tick;
            sim.tick = now;
            if sim.phase != sim::Phase::Playing && cmd.command_kind != "game.inspect" {
                return Err(reject(
                    "GameOver",
                    "The battle is over. Start a new game to play again.",
                ));
            }
            let command = Command::decode(&cmd.command_kind, &cmd.payload).map_err(|err| match err {
                model::ModelError::UnknownKind(kind) => {
                    reject("UnknownCommand", format!("Unknown command '{kind}'."))
                }
                other => reject("InvalidPayload", other.to_string()),
            })?;

            let events = match command {
                Command::GameInspect => {
                    sim.action_message.clear();
                    Vec::new()
                }
                Command::MoveUnits(order) => sim.order_move(order)?,
                Command::AttackUnits(order) => {
                    sim.order_attack(&order.unit_ids, order.target_id)?
                }
                Command::AttackMoveUnits(order) => {
                    sim.order_attack_move(&order.unit_ids, order.x, order.y)?
                }
                Command::HarvestResources(order) => sim.order_harvest(order)?,
                Command::BuildBuilding(order) => sim.order_build(order)?,
                Command::TrainUnits(order) => sim.order_train(order)?,
                Command::CancelProduction(order) => sim.order_cancel_production(order)?,
                Command::StopUnits(order) => sim.order_stop(&order.unit_ids)?,
                Command::SetRally(order) => sim.order_rally(order.building_id, order.x, order.y)?,
            };

            let mut outcome = view_outcome(&mut sim, now);
            outcome.events = events;
            Ok(outcome)
        })
    }

    fn compute_state_hash() -> Sha256Digest {
        STATE.with(|cell| hash_state(&cell.borrow().to_state().to_structured_value()))
    }

    fn export_state(tick: u64) -> Result<StateSnapshot, LifecycleFailure> {
        STATE.with(|cell| {
            let mut sim = cell.borrow_mut();
            sim.tick = tick;
            let state: SimulationState = sim.to_state();
            let structured_state = state.to_structured_value();
            let schedule = sim.compute_schedule(tick);
            let state_digest = hash_state(&structured_state);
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
            let state = SimulationState::decode(&snapshot.structured_state)
                .map_err(|e| failure("InvalidSnapshotPayload", e.to_string()))?;
            sim.restore_state(&state)
                .map_err(|e| failure("InvalidSnapshotState", e))?;
            sim.tick = snapshot.tick;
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
            let state = SimulationState::decode(&prior_state.structured_state)
                .map_err(|e| failure("InvalidSnapshotPayload", e.to_string()))?;
            sim.restore_state(&state)
                .map_err(|e| failure("InvalidSnapshotState", e))?;
            sim.tick = clock.tick;
            Ok(sim.compute_schedule(clock.tick))
        })
    }
}

export!(BosWarsComponent);
