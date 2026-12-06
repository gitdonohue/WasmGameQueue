//! TermFarm in the browser: the `termfarm-client` session controller on the WasmGameQueue web
//! runtime, exposed to JavaScript. It runs inside a Web Worker (see `www/worker.js`) because the
//! browser sandbox compiles the game logic synchronously.

use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Value, json};
use termfarm_client::runtime::CatalogError;
use termfarm_client::{FarmView, SessionController, TermFarmCatalog, format_duration};
use wasm_bindgen::prelude::*;
use wasm_game_queue_web::BrowserComponentSandboxFactory;

const SESSION_ID: &str = "termfarm-offline-01";

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
pub struct TermFarmWeb {
    session: SessionController,
}

fn outcome((ok, message): (bool, String)) -> String {
    json!({ "ok": ok, "message": message }).to_string()
}

#[wasm_bindgen]
impl TermFarmWeb {
    /// `files` maps artifact paths relative to the catalog (`catalog.json`, `termfarm_logic.wasm`,
    /// `data/*.wgqv`) to their bytes.
    #[wasm_bindgen(constructor)]
    pub fn new(files: js_sys::Map) -> Result<TermFarmWeb, JsError> {
        let mut bytes: HashMap<String, Vec<u8>> = HashMap::new();
        files.for_each(&mut |value, key| {
            if let Some(path) = key.as_string() {
                bytes.insert(path, js_sys::Uint8Array::new(&value).to_vec());
            }
        });
        let catalog = TermFarmCatalog::load_with(|path| {
            bytes.get(path).cloned().ok_or_else(|| {
                CatalogError::InvalidData(format!("Artifact '{path}' was not downloaded."))
            })
        })
        .map_err(|e| JsError::new(&e))?;
        let session =
            SessionController::with_sandbox_factory(catalog, Rc::new(BrowserComponentSandboxFactory::new()));
        Ok(TermFarmWeb { session })
    }

    /// The list of files `new` needs, read from `catalog.json`.
    #[wasm_bindgen(js_name = requiredFiles)]
    pub fn required_files(catalog_json: &str) -> Result<Vec<String>, JsError> {
        let root: Value = serde_json::from_str(catalog_json).map_err(|e| JsError::new(&e.to_string()))?;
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

    /// Replays a `.wgqi` archive (the autosave). On failure the session is left empty.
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

    /// Advances the live clock; returns the messages of autonomous events that fired.
    pub fn tick(&mut self, seconds: u32) -> Vec<String> {
        self.session.tick_real_time(seconds as u64)
    }

    #[wasm_bindgen(js_name = fastForward)]
    pub fn fast_forward(&mut self, ticks: u32) -> Vec<String> {
        self.session.fast_forward(ticks as u64).1
    }

    /// Fast-forwards by one market rotation period.
    #[wasm_bindgen(js_name = warpRotation)]
    pub fn warp_rotation(&mut self) -> Vec<String> {
        let ticks = self.session.current_farm.market_rotation_ticks.max(1);
        self.session.fast_forward(ticks).1
    }

    #[wasm_bindgen(js_name = buySeed)]
    pub fn buy_seed(&mut self, seed_id: &str, amount: u32) -> String {
        outcome(self.session.buy_seed(seed_id, amount))
    }

    pub fn plant(&mut self, seed_id: &str, plot_index: Option<u32>) -> String {
        outcome(self.session.plant_seed(seed_id, plot_index))
    }

    pub fn harvest(&mut self, plot_index: Option<u32>) -> String {
        outcome(self.session.harvest(plot_index))
    }

    /// Sells `amount` of `crop_id` (all of it when 0), or the whole barn when `crop_id` is absent.
    pub fn sell(&mut self, crop_id: Option<String>, amount: u32) -> String {
        outcome(self.session.sell_crops(crop_id.as_deref(), amount))
    }

    #[wasm_bindgen(js_name = buyPlot)]
    pub fn buy_plot(&mut self) -> String {
        outcome(self.session.buy_plot())
    }

    #[wasm_bindgen(js_name = rotateMarket)]
    pub fn rotate_market(&mut self) -> String {
        outcome(self.session.rotate_market_now())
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

    /// Replays the recorded command queue on a fresh "server" sequencer and compares hashes.
    pub fn validate(&self) -> String {
        match self.session.validate_session_on_authoritative_server() {
            Ok(r) => json!({
                "ok": r.is_valid,
                "message": r.summary,
                "commandsReplayed": r.commands_replayed,
                "elapsedTicks": r.elapsed_logical_ticks,
                "serverEventSteps": r.server_event_steps,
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

    /// Everything the UI draws, as JSON.
    pub fn state(&self) -> String {
        let s = &self.session;
        let tick = s.display_tick;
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
            .take(40)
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
        json!({
            "tick": tick,
            "clock": format_duration(tick),
            "nextEventTick": s.next_event_tick(),
            "transcript": s.rolling_transcript_digest().to_hex(),
            "logicDigest": s.logic_digest().to_hex(),
            "lastSnapshot": s.last_snapshot_digest.map(|d| d.to_hex()),
            "commands": s.recorded_commands().len(),
            "autonomousSteps": s.total_autonomous_event_steps,
            "sequencerState": format!("{:?}", s.sequencer_state()),
            "component": s.component_info().map(|c| json!({
                "gameId": c.game_id,
                "logicVersion": c.logic_version.to_string(),
            })),
            "namespaces": s.active_static_data_namespaces(),
            "overlays": overlays,
            "activity": activity,
            "farm": farm_json(&s.current_farm, tick),
        })
        .to_string()
    }
}

fn farm_json(f: &FarmView, tick: u64) -> Value {
    json!({
        "coins": f.coins,
        "totalPlots": f.total_plots,
        "readyToHarvest": f.ready_to_harvest,
        "growingCrops": f.growing_crops,
        "totalSeeds": f.total_seeds,
        "totalCrops": f.total_crops,
        "totalBarnValue": f.total_barn_value,
        "nextPlotPrice": f.next_plot_price,
        "canBuyPlot": f.can_buy_plot,
        "manualRotateCost": f.manual_rotate_cost,
        "canRotateMarket": f.can_rotate_market,
        "marketTrendPercent": f.market_trend_percent,
        "marketRotationTicks": f.market_rotation_ticks,
        "nextMarketRotationTick": f.next_market_rotation_tick,
        "marketRotationRemaining": format_duration(f.market_rotation_remaining_at(tick)),
        "plots": f.plots.iter().map(|p| json!({
            "index": p.index,
            "empty": p.is_empty,
            "ready": p.is_ready_at(tick),
            "cropId": p.crop_id,
            "icon": p.icon,
            "progress": p.progress_at(tick),
            "remaining": format_duration(p.remaining_at(tick)),
            "readyAt": p.ready_at,
            "plantedAt": p.planted_at,
        })).collect::<Vec<_>>(),
        "seeds": f.seeds.iter().map(|s| json!({
            "id": s.id, "icon": s.icon, "amount": s.amount,
        })).collect::<Vec<_>>(),
        "crops": f.crops.iter().map(|c| json!({
            "id": c.id, "icon": c.icon, "amount": c.amount,
            "unitSellPrice": c.unit_sell_price, "totalSellValue": c.total_sell_value,
        })).collect::<Vec<_>>(),
        "market": f.market_listings.iter().map(|m| json!({
            "id": m.id, "icon": m.icon,
            "buyPrice": m.buy_price, "sellPrice": m.sell_price,
            "baseBuyPrice": m.base_buy_price, "baseSellPrice": m.base_sell_price,
            "growTime": format_duration(m.grow_time),
            "profitPerSeed": m.profit_per_seed, "trendPercent": m.trend_percent,
            "modified": m.is_modified,
        })).collect::<Vec<_>>(),
    })
}
