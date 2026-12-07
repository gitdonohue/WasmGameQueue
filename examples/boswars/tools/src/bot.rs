// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Deterministic headless bot commander and soak runner.

use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::str::FromStr;

use boswars_client::{BosWarsCatalog, SessionController};
use boswars_model::{BuildingDef, GameView, UnitView};
use serde::Serialize;
use wasm_game_queue_protocol::QueueCommandPayload;

use crate::validation::{ValidationOptions, ValidationReport};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Normal,
    Swarm,
    Idle,
    /// Long economy/queue stress with the ceasefire overlay applied; combat is covered by the
    /// normal and swarm runs.
    Peaceful,
}

impl FromStr for Scenario {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "normal" => Ok(Self::Normal),
            "swarm" => Ok(Self::Swarm),
            "idle" => Ok(Self::Idle),
            "peaceful" => Ok(Self::Peaceful),
            other => Err(format!(
                "unknown scenario '{other}' (normal, swarm, idle, peaceful)"
            )),
        }
    }
}

impl fmt::Display for Scenario {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Normal => "normal",
            Self::Swarm => "swarm",
            Self::Idle => "idle",
            Self::Peaceful => "peaceful",
        })
    }
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed.max(1) }
    }
    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn bounded(&mut self, bound: u64) -> u64 {
        if bound == 0 { 0 } else { self.next() % bound }
    }
}

#[derive(Debug, Default)]
pub struct BotRun {
    pub ticks: u64,
    pub commands: usize,
    pub event_steps: usize,
    pub phase: String,
    pub sequencer_state: String,
    pub units: u32,
    pub buildings: u32,
    pub rejected_actions: usize,
}

struct Bot {
    scenario: Scenario,
    rng: SplitMix64,
    scout_id: Option<u32>,
    scout_second_target: bool,
    next_economy: u64,
    next_build: u64,
    next_train: u64,
    next_attack: u64,
    next_rally: u64,
    rejected_actions: usize,
}

impl Bot {
    fn new(seed: u64, scenario: Scenario) -> Self {
        Self {
            scenario,
            rng: SplitMix64::new(seed),
            scout_id: None,
            scout_second_target: false,
            next_economy: 0,
            next_build: 0,
            next_train: 0,
            next_attack: 600,
            next_rally: 300,
            rejected_actions: 0,
        }
    }

    fn run(&mut self, controller: &mut SessionController, ticks: u64) -> BotRun {
        if self.scenario != Scenario::Idle {
            self.act(controller, 0);
        }
        let mut run = BotRun::default();
        for tick in 1..=ticks {
            if self.scenario != Scenario::Idle && tick % 5 == 0 {
                self.act(controller, tick);
            }
            controller.advance_tick();
            run.ticks = tick;
            if controller.sequencer_state() != boswars_client::runtime::SequencerState::Active {
                break;
            }
            if controller.current_view.phase != "playing" {
                break;
            }
        }
        run.commands = controller.command_count();
        run.event_steps = controller.total_autonomous_event_steps;
        run.phase = controller.current_view.phase.clone();
        run.sequencer_state = format!("{:?}", controller.sequencer_state());
        run.units = controller.current_view.unit_count;
        run.buildings = controller.current_view.building_count;
        run.rejected_actions = self.rejected_actions;
        run
    }

    fn act(&mut self, controller: &mut SessionController, tick: u64) {
        let view = controller.current_view.clone();
        if view.phase != "playing" {
            return;
        }
        if tick >= self.next_economy {
            self.next_economy = tick + 15;
            self.manage_economy(controller, &view);
        }
        let oil_visible = view.resources.iter().any(|r| r.kind == "oil");
        if tick >= 180 && self.scout_id.is_none() && !oil_visible {
            self.scout(controller, &view, tick);
        }
        if tick >= 500
            && !oil_visible
            && !self.scout_second_target
            && let Some(scout) = self.scout_id
        {
            self.scout_second_target = true;
            let target = (view.map_width / 2 + 3, view.map_height / 2 - 2);
            let (ok, _) = controller.move_units(vec![scout], target.0, target.1);
            if !ok {
                self.rejected_actions += 1;
            }
        }
        if tick >= self.next_build {
            self.next_build = tick + 30;
            self.build(controller, &view, tick);
        }
        if tick >= self.next_train {
            self.next_train = tick + 30;
            self.train(controller, &view);
        }
        if tick >= self.next_attack {
            let interval = if self.scenario == Scenario::Swarm { 360 } else { 720 };
            self.next_attack = tick + interval + self.rng.bounded(120);
            self.attack(controller, &view);
        }
        if tick >= self.next_rally {
            self.next_rally = tick + 600;
            self.rally(controller, &view);
        }
    }

    fn manage_economy(&mut self, controller: &mut SessionController, view: &GameView) {
        let gold_fields: Vec<_> = view
            .resources
            .iter()
            .filter(|r| r.kind == "gold" && r.amount > 0)
            .collect();
        if gold_fields.is_empty() {
            return;
        }
        for worker in view
            .units
            .iter()
            .filter(|u| u.owner == 0 && u.kind == "worker" && u.state == "idle")
        {
            if Some(worker.id) == self.scout_id {
                continue;
            }
            let Some(gold) = gold_fields
                .iter()
                .min_by_key(|r| distance_key(worker, r.x, r.y, r.id))
            else {
                continue;
            };
            let (ok, _) = controller.harvest_resources(vec![worker.id], gold.id);
            if !ok {
                self.rejected_actions += 1;
            }
        }
    }

    fn scout(&mut self, controller: &mut SessionController, view: &GameView, tick: u64) {
        let Some(worker) = view
            .units
            .iter()
            .filter(|u| u.owner == 0 && u.kind == "worker")
            .last()
        else {
            return;
        };
        self.scout_id = Some(worker.id);
        let target = if tick < 500 {
            (view.map_width / 2, view.map_height / 2)
        } else {
            (view.map_width / 2 + 3, view.map_height / 2 - 2)
        };
        let (ok, _) = controller.move_units(vec![worker.id], target.0, target.1);
        if !ok {
            self.rejected_actions += 1;
        }
    }

    fn build(&mut self, controller: &mut SessionController, view: &GameView, tick: u64) {
        let has_depot = view
            .buildings
            .iter()
            .any(|b| b.owner == 0 && b.kind == "depot");
        let has_barracks = view
            .buildings
            .iter()
            .any(|b| b.owner == 0 && b.kind == "barracks");
        let has_factory = view
            .buildings
            .iter()
            .any(|b| b.owner == 0 && b.kind == "factory");
        let depots = view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == "depot")
            .count();
        let turrets = view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == "turret")
            .count();
        let barracks = view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == "barracks")
            .count();
        let derricks = view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.kind == "derrick")
            .count();
        let workers = view
            .units
            .iter()
            .filter(|u| u.owner == 0 && u.kind == "worker")
            .count();

        let need_supply = view.supply_cap.saturating_sub(view.supply_used) < 5;
        let oil_field = view
            .resources
            .iter()
            .find(|r| r.kind == "oil" && !r.has_derrick)
            .cloned();

        let priority: &[&str] = if !has_depot {
            &["depot"]
        } else if oil_field.is_some() && derricks < 2 && tick >= 300 {
            &["derrick"]
        } else if !has_barracks {
            &["barracks"]
        } else if turrets < 2 && view.gold >= 180 && view.oil >= 20 {
            &["turret"]
        } else if need_supply || depots < 5 && view.supply_used + 3 > view.supply_cap {
            &["depot"]
        } else if !has_factory && view.gold >= 380 && view.oil >= 140 {
            &["factory"]
        } else if barracks < 2 && view.gold >= 320 && view.supply_cap >= 22 {
            &["barracks"]
        } else if turrets < 6 && view.gold >= 180 && view.oil >= 20 {
            &["turret"]
        } else if depots < 6 && view.supply_used + 2 >= view.supply_cap {
            &["depot"]
        } else {
            &[]
        };

        for kind in priority {
            if kind == &"derrick" {
                if let Some(oil) = &oil_field {
                    if let Some(worker) = self.builder(view) {
                        let (ok, _) = controller.build_building(worker, "derrick", oil.x, oil.y);
                        if ok {
                            if Some(worker) == self.scout_id {
                                self.scout_id = None;
                            }
                            return;
                        }
                        self.rejected_actions += 1;
                    }
                }
                continue;
            }
            let Some(def) = view.building_types.iter().find(|d| d.id == *kind) else {
                continue;
            };
            let Some((x, y)) = find_build_spot(view, def, workers) else {
                continue;
            };
            if let Some(worker) = self.builder(view) {
                let (ok, _) = controller.build_building(worker, kind, x, y);
                if ok {
                    return;
                }
                self.rejected_actions += 1;
            }
        }
    }

    fn train(&mut self, controller: &mut SessionController, view: &GameView) {
        let army_target = if self.scenario == Scenario::Swarm { 30 } else { 24 };
        let worker_target = if self.scenario == Scenario::Swarm { 12 } else { 8 };
        if let Some(hq) = view
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == "hq" && b.complete)
        {
            if hq.train.is_empty()
                && view.worker_count < worker_target
                && view.supply_used.saturating_add(1) <= view.supply_cap
                && view.gold >= 50
            {
                let (ok, _) = controller.train_units(hq.id, "worker", 1);
                if !ok {
                    self.rejected_actions += 1;
                }
            }
        }
        let army_count = view.army_count;
        for building in view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.complete)
        {
            if !building.train.is_empty() {
                continue;
            }
            let Some(def) = view.building_types.iter().find(|d| d.id == building.kind) else {
                continue;
            };
            for unit_id in &def.produces {
                let Some(unit) = view.unit_types.iter().find(|u| &u.id == unit_id) else {
                    continue;
                };
                if unit_id == "worker" {
                    continue;
                }
                let supply_ok = view.supply_used.saturating_add(unit.supply) <= view.supply_cap;
                if !supply_ok || view.gold < unit.cost_gold || view.oil < unit.cost_oil {
                    continue;
                }
                if army_count >= army_target {
                    continue;
                }
                let (ok, _) = controller.train_units(building.id, unit_id, 1);
                if ok {
                    return;
                }
                self.rejected_actions += 1;
            }
        }
    }

    fn attack(&mut self, controller: &mut SessionController, view: &GameView) {
        let Some(hq) = view
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == "hq")
        else {
            return;
        };
        let attackers: Vec<u32> = view
            .units
            .iter()
            .filter(|u| {
                u.owner == 0
                    && view
                        .unit_types
                        .iter()
                        .find(|d| d.id == u.kind)
                        .is_some_and(|d| d.can_attack)
            })
            .map(|u| u.id)
            .collect();
        let minimum = if self.scenario == Scenario::Swarm { 3 } else { 5 };
        if attackers.len() < minimum {
            return;
        }
        // Keep the army on a defensive staging line near the base. Normal runs must not race to
        // the enemy HQ and end the session early; the swarm scenario pushes toward the middle.
        let (x, y) = if self.scenario == Scenario::Swarm {
            (view.map_width / 2, view.map_height / 2)
        } else {
            (
                (hq.x + 4).min(view.map_width.saturating_sub(1)),
                hq.y.saturating_sub(3),
            )
        };
        let (ok, _) = controller.attack_move_units(attackers, x, y);
        if !ok {
            self.rejected_actions += 1;
        }
    }

    fn rally(&mut self, controller: &mut SessionController, view: &GameView) {
        let Some(hq) = view
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == "hq")
        else {
            return;
        };
        let x = (hq.x + 4).min(view.map_width.saturating_sub(1));
        let y = hq.y.saturating_sub(3);
        for building in view
            .buildings
            .iter()
            .filter(|b| b.owner == 0 && b.complete && (b.kind == "barracks" || b.kind == "factory"))
        {
            let _ = controller.set_rally(building.id, x, y);
        }
    }

    fn builder<'a>(&self, view: &'a GameView) -> Option<u32> {
        view.units
            .iter()
            .filter(|u| u.owner == 0 && u.kind == "worker" && u.state != "building")
            .map(|u| u.id)
            .next()
    }
}

fn distance_key(unit: &UnitView, x: u32, y: u32, id: u32) -> (u64, u32) {
    let dx = unit.x - x as f64;
    let dy = unit.y - y as f64;
    ((dx * dx + dy * dy) as u64, id)
}

fn find_build_spot(view: &GameView, def: &BuildingDef, worker_count: usize) -> Option<(u32, u32)> {
    let hq = view
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == "hq")?;
    let offsets = [
        (3, 0),
        (0, 3),
        (4, 2),
        (2, 4),
        (5, 0),
        (0, 5),
        (5, 4),
        (2, 6),
        (6, 6),
        (-2, 2),
        (6, 1),
        (1, 6),
        (8, 8),
    ];
    let mut candidates: Vec<(u32, u32)> = offsets
        .iter()
        .map(|(dx, dy)| {
            (
                (hq.x as i32 + dx).max(0) as u32,
                (hq.y as i32 + dy).max(0) as u32,
            )
        })
        .collect();
    if worker_count > 6 {
        candidates.push((hq.x + 7, hq.y.saturating_sub(2)));
    }
    for (x, y) in candidates {
        if valid_build_spot(view, def, x, y) {
            return Some((x, y));
        }
    }
    None
}

fn valid_build_spot(view: &GameView, def: &BuildingDef, x: u32, y: u32) -> bool {
    let w = def.width.max(1);
    let h = def.height.max(1);
    if x + w > view.map_width || y + h > view.map_height {
        return false;
    }
    if def.requires_oil_patch {
        return view
            .resources
            .iter()
            .any(|r| r.kind == "oil" && !r.has_derrick && r.x == x && r.y == y);
    }
    for ty in y..y + h {
        for tx in x..x + w {
            let Some(tile) = view.tiles.get((ty * view.map_width + tx) as usize) else {
                return false;
            };
            if !tile.explored || matches!(tile.terrain, 2 | 3 | 4) {
                return false;
            }
            if view
                .resources
                .iter()
                .any(|r| r.x == tx && r.y == ty)
            {
                return false;
            }
            if view.buildings.iter().any(|b| {
                tx >= b.x && tx < b.x + b.width && ty >= b.y && ty < b.y + b.height
            }) {
                return false;
            }
            if view
                .units
                .iter()
                .any(|u| u.x.floor() as u32 == tx && u.y.floor() as u32 == ty)
            {
                return false;
            }
        }
    }
    true
}

#[derive(Clone, Debug)]
pub struct SoakOptions {
    pub minutes: u64,
    pub seed: u64,
    pub out_dir: PathBuf,
    pub scenario: Scenario,
    pub artifacts_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoakReport {
    pub ok: bool,
    pub game_id: String,
    pub scenario: String,
    pub seed: u64,
    pub minutes: u64,
    pub planned_ticks: u64,
    pub ticks: u64,
    pub completed: bool,
    pub phase: String,
    pub sequencer_state: String,
    pub commands: usize,
    pub event_steps: usize,
    pub domain_commands: usize,
    pub guest_calls_estimate: usize,
    pub guest_calls_per_second: f64,
    pub rejected_actions: usize,
    pub units: u32,
    pub buildings: u32,
    pub archive_bytes: usize,
    pub upload_bytes: usize,
    pub archive_path: String,
    pub upload_path: String,
    pub client_state: String,
    pub client_transcript: String,
    pub report_path: String,
    pub validator: ValidationReport,
}

pub fn run_soak(options: &SoakOptions) -> Result<SoakReport, String> {
    let artifacts_dir = options
        .artifacts_dir
        .clone()
        .unwrap_or_else(BosWarsCatalog::default_artifacts_dir);
    let catalog = BosWarsCatalog::load(&artifacts_dir)?;
    let game_id = catalog.inner.game_id.clone();
    let mut controller = SessionController::new(catalog);
    controller.start_new_session(options.seed, &format!("soak-{}", options.seed));
    if matches!(options.scenario, Scenario::Idle | Scenario::Peaceful) {
        let (ok, message) = controller.apply_live_ops_overlay("ceasefire");
        if !ok {
            return Err(format!("Failed to apply ceasefire overlay: {message}"));
        }
    }

    let planned_ticks = options.minutes.saturating_mul(60).saturating_mul(10);
    let mut bot = Bot::new(options.seed, options.scenario);
    let run = bot.run(&mut controller, planned_ticks);
    let archive = controller.export_portable_replay_archive();
    let upload = controller.export_server_upload();
    let state = controller.current_state_digest();
    let transcript = controller.rolling_transcript_digest();

    fs::create_dir_all(&options.out_dir)
        .map_err(|e| format!("Failed to create '{}': {e}", options.out_dir.display()))?;
    let archive_path = options.out_dir.join("session.archive.wgqi");
    let upload_path = options.out_dir.join("session.upload.wgqi");
    fs::write(&archive_path, &archive).map_err(|e| format!("Failed to write archive: {e}"))?;
    fs::write(&upload_path, &upload).map_err(|e| format!("Failed to write upload: {e}"))?;

    let validation_options = ValidationOptions {
        upload_path: upload_path.clone(),
        artifacts_dir: Some(artifacts_dir),
        expected_state: Some(state),
        expected_transcript: Some(transcript),
    };
    let validator = validate_with_subprocess(&validation_options)?;
    let report_path = options.out_dir.join("report.json");

    let domain_commands = controller
        .recorded_commands()
        .iter()
        .filter(|cmd| matches!(cmd.command, QueueCommandPayload::DomainCommand { .. }))
        .count();
    let guest_calls_estimate = run.event_steps
        + domain_commands
        + 2
        + controller.active_static_data_namespaces().len();
    let guest_calls_per_second = if run.ticks == 0 {
        0.0
    } else {
        guest_calls_estimate as f64 / (run.ticks as f64 / 10.0)
    };
    let ok = validator.ok
        && run.sequencer_state == "Active"
        && validator.state_digest == state.to_hex()
        && validator.transcript_digest == transcript.to_hex();
    let report = SoakReport {
        ok,
        game_id,
        scenario: options.scenario.to_string(),
        seed: options.seed,
        minutes: options.minutes,
        planned_ticks,
        ticks: run.ticks,
        completed: run.ticks >= planned_ticks,
        phase: run.phase,
        sequencer_state: run.sequencer_state,
        commands: run.commands,
        event_steps: run.event_steps,
        domain_commands,
        guest_calls_estimate,
        guest_calls_per_second,
        rejected_actions: run.rejected_actions,
        units: run.units,
        buildings: run.buildings,
        archive_bytes: archive.len(),
        upload_bytes: upload.len(),
        archive_path: archive_path.display().to_string(),
        upload_path: upload_path.display().to_string(),
        client_state: state.to_hex(),
        client_transcript: transcript.to_hex(),
        report_path: report_path.display().to_string(),
        validator,
    };
    fs::write(
        &report_path,
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("Failed to write report: {e}"))?;
    Ok(report)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixRunSummary {
    pub ok: bool,
    pub seed: u64,
    pub scenario: String,
    pub minutes: u64,
    pub ticks: u64,
    pub completed: bool,
    pub commands: usize,
    pub event_steps: usize,
    pub upload_bytes: usize,
    pub archive_bytes: usize,
    pub state: String,
    pub transcript: String,
    pub directory: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixReport {
    pub ok: bool,
    pub quick: bool,
    pub matrix_path: String,
    pub runs: Vec<MatrixRunSummary>,
}

pub struct MatrixOptions {
    pub out_dir: PathBuf,
    pub minutes: u64,
    pub long_minutes: u64,
    pub quick: bool,
    pub artifacts_dir: Option<PathBuf>,
}

pub fn run_matrix(options: &MatrixOptions) -> Result<MatrixReport, String> {
    // Three 30-minute seeds, one 2-hour run, one swarm run, and one idle run. Quick mode scales
    // the same shape down for CI and local smoke tests.
    let configs: Vec<(u64, Scenario, u64)> = if options.quick {
        vec![
            (42, Scenario::Normal, 1),
            (43, Scenario::Normal, 1),
            (44, Scenario::Swarm, 1),
            (45, Scenario::Idle, 1),
        ]
    } else {
        vec![
            (42, Scenario::Normal, options.minutes),
            (43, Scenario::Normal, options.minutes),
            (44, Scenario::Normal, options.minutes),
            (42, Scenario::Peaceful, options.long_minutes),
            (42, Scenario::Swarm, options.minutes),
            (42, Scenario::Idle, 10),
        ]
    };
    fs::create_dir_all(&options.out_dir)
        .map_err(|e| format!("Failed to create '{}': {e}", options.out_dir.display()))?;
    let mut runs = Vec::new();
    for (seed, scenario, minutes) in configs {
        let dir = options
            .out_dir
            .join(format!("{scenario}-seed{seed}-{minutes}m"));
        eprintln!(
            "matrix: running scenario={scenario} seed={seed} minutes={minutes} -> {}",
            dir.display()
        );
        let report = run_soak(&SoakOptions {
            minutes,
            seed,
            out_dir: dir.clone(),
            scenario,
            artifacts_dir: options.artifacts_dir.clone(),
        })?;
        runs.push(MatrixRunSummary {
            ok: report.ok,
            seed,
            scenario: report.scenario.clone(),
            minutes,
            ticks: report.ticks,
            completed: report.completed,
            commands: report.commands,
            event_steps: report.event_steps,
            upload_bytes: report.upload_bytes,
            archive_bytes: report.archive_bytes,
            state: report.client_state.clone(),
            transcript: report.client_transcript.clone(),
            directory: dir.display().to_string(),
        });
    }
    let matrix_path = options.out_dir.join("matrix.json");
    let report = MatrixReport {
        ok: runs.iter().all(|r| r.ok && r.completed),
        quick: options.quick,
        matrix_path: matrix_path.display().to_string(),
        runs,
    };
    fs::write(
        &matrix_path,
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("Failed to write matrix report: {e}"))?;
    Ok(report)
}

/// The soak command runs the standalone validator as a separate process, matching the server
/// trust boundary. Tests can call `validate_upload` directly.
fn validate_with_subprocess(
    options: &ValidationOptions,
) -> Result<ValidationReport, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find validator executable: {e}"))?;
    let mut command = Command::new(exe);
    command
        .arg("validate")
        .arg(&options.upload_path)
        .arg("--json")
        .arg("--expect-state")
        .arg(
            options
                .expected_state
                .ok_or_else(|| "soak requires an expected state digest".to_string())?
                .to_hex(),
        )
        .arg("--expect-transcript")
        .arg(
            options
                .expected_transcript
                .ok_or_else(|| "soak requires an expected transcript digest".to_string())?
                .to_hex(),
        );
    if let Some(dir) = &options.artifacts_dir {
        command.arg("--artifacts").arg(dir);
    }
    let output = command
        .output()
        .map_err(|e| format!("Failed to launch validator process: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: ValidationReport = serde_json::from_str(stdout.trim()).map_err(|e| {
        format!(
            "Validator returned unreadable JSON ({e}); stdout: {}; stderr: {}",
            stdout.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )
    })?;
    Ok(report)
}
