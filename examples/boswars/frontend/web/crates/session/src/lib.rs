// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! BosWars session running on the WasmGameQueue browser runtime, exposed to the Web Worker.

use std::collections::HashMap;
use std::rc::Rc;

use boswars_client::runtime::CatalogError;
use boswars_client::{
    BosWarsCatalog, ReplayTimeline, SessionController, SharedSandboxFactory, format_clock,
};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;
use wasm_game_queue_web::BrowserComponentSandboxFactory;

const SESSION_ID: &str = "boswars-offline-01";

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

fn outcome((ok, message): (bool, String)) -> String {
    json!({ "ok": ok, "message": message }).to_string()
}

#[wasm_bindgen]
pub struct BosWarsWeb {
    session: SessionController,
    catalog: BosWarsCatalog,
    sandbox_factory: SharedSandboxFactory,
    replay: Option<ReplayTimeline>,
}

#[wasm_bindgen]
impl BosWarsWeb {
    /// `files` maps artifact paths relative to the catalog (`catalog.json`, `boswars_logic.wasm`,
    /// `data/*.wgqv`) to their bytes.
    #[wasm_bindgen(constructor)]
    pub fn new(files: js_sys::Map) -> Result<BosWarsWeb, JsError> {
        let mut bytes: HashMap<String, Vec<u8>> = HashMap::new();
        files.for_each(&mut |value, key| {
            if let Some(path) = key.as_string() {
                bytes.insert(path, js_sys::Uint8Array::new(&value).to_vec());
            }
        });
        let catalog = BosWarsCatalog::load_with(|path| {
            bytes.get(path).cloned().ok_or_else(|| {
                CatalogError::InvalidData(format!("Artifact '{path}' was not downloaded."))
            })
        })
        .map_err(|e| JsError::new(&e))?;
        let sandbox_factory: SharedSandboxFactory =
            Rc::new(BrowserComponentSandboxFactory::new());
        let session =
            SessionController::with_sandbox_factory(catalog.clone(), sandbox_factory.clone());
        Ok(BosWarsWeb {
            session,
            catalog,
            sandbox_factory,
            replay: None,
        })
    }

    /// Loads a portable archive or compact server upload as a read-only replay timeline.
    #[wasm_bindgen(js_name = loadReplay)]
    pub fn load_replay(&mut self, bytes: &[u8]) -> Result<String, JsError> {
        let timeline = ReplayTimeline::load(
            self.catalog.clone(),
            self.sandbox_factory.clone(),
            bytes,
        )
        .map_err(|e| JsError::new(&e))?;
        let summary = timeline.summary_json();
        self.replay = Some(timeline);
        Ok(summary)
    }

    #[wasm_bindgen(js_name = seekReplay)]
    pub fn seek_replay(&mut self, tick: u64) -> Result<String, JsError> {
        let Some(timeline) = self.replay.as_mut() else {
            return Err(JsError::new("No replay is loaded."));
        };
        timeline.seek(tick).map_err(|e| JsError::new(&e))?;
        Ok(timeline.summary_json())
    }

    #[wasm_bindgen(js_name = replayGame)]
    pub fn replay_game(&self) -> Result<Vec<u8>, JsError> {
        self.replay
            .as_ref()
            .map(|timeline| timeline.view().to_bytes())
            .ok_or_else(|| JsError::new("No replay is loaded."))
    }

    #[wasm_bindgen(js_name = replayState)]
    pub fn replay_state(&self) -> String {
        match &self.replay {
            Some(timeline) => timeline.summary_json(),
            None => json!({ "loaded": false }).to_string(),
        }
    }

    /// The list of files `new` needs, read from `catalog.json`.
    #[wasm_bindgen(js_name = requiredFiles)]
    pub fn required_files(catalog_json: &str) -> Result<Vec<String>, JsError> {
        let root: Value =
            serde_json::from_str(catalog_json).map_err(|e| JsError::new(&e.to_string()))?;
        let mut files = Vec::new();
        if let Some(f) = root["logic"]["file"].as_str() {
            files.push(f.to_string());
        }
        for key in ["bootstrapPacks", "liveOpsOverlays"] {
            for pack in root[key].as_array().into_iter().flatten() {
                if let Some(f) = pack["file"].as_str() {
                    files.push(f.to_string());
                }
            }
        }
        Ok(files)
    }

    #[wasm_bindgen(js_name = newSession)]
    pub fn new_session(&mut self, seed: u64) {
        self.session.start_new_session(seed.max(1), SESSION_ID);
    }

    #[wasm_bindgen(js_name = loadArchive)]
    pub fn load_archive(&mut self, archive: &[u8]) -> Result<(), JsError> {
        self.session
            .load_portable_replay_archive(archive)
            .map_err(|e| JsError::new(&e))
    }

    #[wasm_bindgen(js_name = exportArchive)]
    pub fn export_archive(&self) -> Vec<u8> {
        self.session.export_portable_replay_archive()
    }

    /// Compact server upload: commands only, no bundled artifacts.
    #[wasm_bindgen(js_name = exportUpload)]
    pub fn export_upload(&self) -> Vec<u8> {
        self.session.export_server_upload()
    }

    /// Replays a compact upload against this session's trusted catalog.
    #[wasm_bindgen(js_name = loadUpload)]
    pub fn load_upload(&mut self, upload: &[u8]) -> Result<(), JsError> {
        self.session
            .load_server_upload(upload)
            .map_err(|e| JsError::new(&e))
    }

    /// Advances the simulation clock. The worker calls this at 10 ticks per second.
    pub fn tick(&mut self, ticks: u32) -> Vec<String> {
        self.session.tick_real_time(ticks as u64)
    }

    #[wasm_bindgen(js_name = moveUnits)]
    pub fn move_units(&mut self, ids: js_sys::Uint32Array, x: u32, y: u32) -> String {
        outcome(self.session.move_units(ids.to_vec(), x, y))
    }

    #[wasm_bindgen(js_name = attackUnits)]
    pub fn attack_units(&mut self, ids: js_sys::Uint32Array, target_id: u32) -> String {
        outcome(self.session.attack_units(ids.to_vec(), target_id))
    }

    #[wasm_bindgen(js_name = attackMoveUnits)]
    pub fn attack_move_units(&mut self, ids: js_sys::Uint32Array, x: u32, y: u32) -> String {
        outcome(self.session.attack_move_units(ids.to_vec(), x, y))
    }

    #[wasm_bindgen(js_name = harvestResources)]
    pub fn harvest_resources(&mut self, ids: js_sys::Uint32Array, resource_id: u32) -> String {
        outcome(self.session.harvest_resources(ids.to_vec(), resource_id))
    }

    #[wasm_bindgen(js_name = buildBuilding)]
    pub fn build_building(&mut self, worker_id: u32, building_id: &str, x: u32, y: u32) -> String {
        outcome(self.session.build_building(worker_id, building_id, x, y))
    }

    #[wasm_bindgen(js_name = trainUnits)]
    pub fn train_units(&mut self, building_id: u32, unit_id: &str, count: u32) -> String {
        outcome(self.session.train_units(building_id, unit_id, count))
    }

    #[wasm_bindgen(js_name = cancelProduction)]
    pub fn cancel_production(&mut self, building_id: u32, slot: Option<u32>) -> String {
        outcome(self.session.cancel_production(building_id, slot))
    }

    #[wasm_bindgen(js_name = stopUnits)]
    pub fn stop_units(&mut self, ids: js_sys::Uint32Array) -> String {
        outcome(self.session.stop_units(ids.to_vec()))
    }

    #[wasm_bindgen(js_name = setRally)]
    pub fn set_rally(&mut self, building_id: u32, x: u32, y: u32) -> String {
        outcome(self.session.set_rally(building_id, x, y))
    }

    #[wasm_bindgen(js_name = applyOverlay)]
    pub fn apply_overlay(&mut self, overlay_id: &str) -> String {
        outcome(self.session.apply_live_ops_overlay(overlay_id))
    }

    pub fn snapshot(&mut self) -> String {
        match self.session.create_checkpoint_snapshot() {
            Ok(d) => outcome((true, format!("Checkpoint snapshot {}", d.to_hex()))),
            Err(e) => outcome((false, e)),
        }
    }

    pub fn validate(&self) -> String {
        match self.session.validate_session_on_authoritative_server() {
            Ok(r) => json!({
                "ok": r.is_valid,
                "message": r.summary,
                "commandsReplayed": r.commands_replayed,
                "uploadBytes": r.upload_bytes,
                "elapsedTicks": r.elapsed_logical_ticks,
                "serverEventSteps": r.server_event_steps,
                "autonomousEvents": r.autonomous_events,
                "clientState": r.client_state_digest.to_hex(),
                "serverState": r.server_state_digest.to_hex(),
                "clientTranscript": r.client_transcript_digest.to_hex(),
                "serverTranscript": r.server_transcript_digest.to_hex(),
                "replayMs": r.replay_duration.as_secs_f64() * 1000.0,
            })
            .to_string(),
            Err(e) => outcome((false, e)),
        }
    }

    /// The current game view as the binary encoding of `model/boswars.wit`; the Rust front-end
    /// decodes it with the generated `GameView` codec.
    pub fn game(&self) -> Vec<u8> {
        self.session.current_view.to_bytes()
    }

    pub fn state(&self) -> String {
        let s = &self.session;
        let view = &s.current_view;
        let overlays: Vec<Value> = s
            .catalog()
            .live_ops_overlays()
            .into_iter()
            .map(|o| {
                json!({
                    "active": s.is_overlay_active(&o.id),
                    "id": o.id,
                    "title": o.title,
                    "icon": o.icon,
                })
            })
            .collect();
        let activity: Vec<Value> = s
            .activity_log()
            .iter()
            .rev()
            .take(50)
            .map(|a| {
                json!({
                    "sequence": a.sequence,
                    "tick": a.tick,
                    "command": a.command_summary,
                    "status": format!("{:?}", a.status),
                    "detail": a.detail,
                    "steppedEvents": a.stepped_events,
                    "nextEventTick": a.next_event_tick,
                })
            })
            .collect();
        let event_log: Vec<Value> = s
            .event_log()
            .iter()
            .rev()
            .take(40)
            .map(|m| Value::String(m.clone()))
            .collect();
        json!({
            "tick": s.display_tick,
            "clock": format_clock(s.display_tick),
            "simulationTick": view.tick,
            "stateDigest": s.current_state_digest().to_hex(),
            "phase": view.phase,
            "gold": view.gold,
            "oil": view.oil,
            "supplyUsed": view.supply_used,
            "supplyCap": view.supply_cap,
            "wave": view.wave,
            "nextWaveTick": view.next_wave_tick,
            "nextEventTick": s.next_event_tick(),
            "transcript": s.rolling_transcript_digest().to_hex(),
            "logicDigest": s.logic_digest().to_hex(),
            "lastSnapshot": s.last_snapshot_digest.map(|d| d.to_hex()),
            "commands": s.command_count(),
            "autonomousSteps": s.total_autonomous_event_steps,
            "sequencerState": format!("{:?}", s.sequencer_state()),
            "component": s.component_info().map(|c| json!({
                "gameId": c.game_id,
                "logicVersion": c.logic_version.to_string(),
            })),
            "namespaces": s.active_static_data_namespaces(),
            "overlays": overlays,
            "activity": activity,
            "eventLog": event_log,
            "actionMessage": view.action_message,
            "unitCount": view.unit_count,
            "armyCount": view.army_count,
            "workerCount": view.worker_count,
            "buildingCount": view.building_count,
            "playerHqHp": view.player_hq_hp,
            "playerHqMaxHp": view.player_hq_max_hp,
            "enemyHqHp": view.enemy_hq_hp,
            "enemyHqMaxHp": view.enemy_hq_max_hp,
        })
        .to_string()
    }
}
