// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! The browser front-end: DOM, input, worker protocol, persistence and HUD.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use boswars_model::{BuildingView, GameView, UnitView};
use js_sys::{Array, Math, Object, Reflect, Uint8Array};
use serde_json::Value;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    Blob, BlobPropertyBag, CanvasRenderingContext2d, Document, Element, HtmlAnchorElement,
    HtmlCanvasElement, HtmlElement, HtmlInputElement, KeyboardEvent, MessageEvent, MouseEvent,
    Url, WheelEvent, Window, Worker, WorkerOptions, WorkerType,
};

use crate::idb;
use crate::render::{self, Camera, DragBox, RenderInput, TerrainCache, UnitSpread};

const TICKS_PER_SECOND: f64 = 10.0;
const AUTOSAVE_INTERVAL_MS: f64 = 10_000.0;

#[derive(Clone, Debug)]
enum Mode {
    Normal,
    AttackMove,
    Build(String),
}

struct App {
    worker: Worker,
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    replay_canvas: HtmlCanvasElement,
    replay_ctx: CanvasRenderingContext2d,
    minimap: HtmlCanvasElement,
    document: Document,
    window: Window,

    state: Option<Value>,
    view: Option<GameView>,
    previous: Option<GameView>,
    view_time: f64,
    spread: UnitSpread,
    selection: BTreeSet<u32>,
    selected_resource: Option<u32>,
    camera: Camera,
    camera_ready: bool,
    mode: Mode,
    drag: Option<DragBox>,
    drag_start: (f64, f64),
    pan: Option<(f64, f64)>,
    mouse: (f64, f64),
    keys: HashSet<String>,
    hover_tile: Option<(u32, u32)>,

    terrain: Option<TerrainCache>,
    epoch: u64,
    stage_width: f64,
    stage_height: f64,
    started: bool,
    running: bool,
    speed: u64,
    tab: String,
    validation: Option<Value>,
    save_pending: bool,
    export_requested: bool,
    last_archive_bytes: Option<usize>,
    last_upload_bytes: Option<usize>,
    last_save: f64,
    last_minimap: f64,
    last_log: String,
    last_selection: String,
    last_command: String,
    last_build: String,
    last_train: String,
    last_notice: String,

    replay_view: Option<GameView>,
    replay_previous: Option<GameView>,
    replay_time: f64,
    replay_spread: UnitSpread,
    replay_terrain: Option<TerrainCache>,
    replay_epoch: u64,
    replay_tick: u64,
    replay_max_tick: u64,
    replay_commands: u64,
    replay_checkpoints: u64,
    replay_kind: String,
    replay_source: String,
    replay_name: String,
    replay_loaded: bool,
    replay_playing: bool,
    replay_speed: u64,
}

impl App {
    fn new() -> Result<Rc<RefCell<Self>>, JsValue> {
        let window = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?;
        let document = window
            .document()
            .ok_or_else(|| JsValue::from_str("no document"))?;
        let canvas = document
            .get_element_by_id("game-canvas")
            .and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok())
            .ok_or_else(|| JsValue::from_str("missing #game-canvas"))?;
        let ctx = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("no 2d context"))?
            .dyn_into::<CanvasRenderingContext2d>()?;
        let minimap = document
            .get_element_by_id("minimap")
            .and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok())
            .ok_or_else(|| JsValue::from_str("missing #minimap"))?;
        let replay_canvas = document
            .get_element_by_id("replay-canvas")
            .and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok())
            .ok_or_else(|| JsValue::from_str("missing #replay-canvas"))?;
        let replay_ctx = replay_canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("no replay 2d context"))?
            .dyn_into::<CanvasRenderingContext2d>()?;

        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options("worker.js", &options)?;

        let app = Rc::new(RefCell::new(Self {
            worker,
            canvas,
            ctx,
            replay_canvas,
            replay_ctx,
            minimap,
            document,
            window,
            state: None,
            view: None,
            previous: None,
            view_time: 0.0,
            spread: UnitSpread::default(),
            selection: BTreeSet::new(),
            selected_resource: None,
            camera: Camera::default(),
            camera_ready: false,
            mode: Mode::Normal,
            drag: None,
            drag_start: (0.0, 0.0),
            pan: None,
            mouse: (0.0, 0.0),
            keys: HashSet::new(),
            hover_tile: None,
            terrain: None,
            epoch: 0,
            stage_width: 800.0,
            stage_height: 500.0,
            started: false,
            running: true,
            speed: 1,
            tab: "battle".to_string(),
            validation: None,
            save_pending: false,
            export_requested: false,
            last_archive_bytes: None,
            last_upload_bytes: None,
            last_save: 0.0,
            last_minimap: 0.0,
            last_log: String::new(),
            last_selection: String::new(),
            last_command: String::new(),
            last_build: String::new(),
            last_train: String::new(),
            last_notice: String::new(),
            replay_view: None,
            replay_previous: None,
            replay_time: 0.0,
            replay_spread: UnitSpread::default(),
            replay_terrain: None,
            replay_epoch: 0,
            replay_tick: 0,
            replay_max_tick: 0,
            replay_commands: 0,
            replay_checkpoints: 0,
            replay_kind: String::new(),
            replay_source: String::new(),
            replay_name: String::new(),
            replay_loaded: false,
            replay_playing: false,
            replay_speed: 1,
        }));
        Self::wire(&app)?;
        Self::start_restore(&app);
        Self::animate(&app);
        Ok(app)
    }

    fn wire(app: &Rc<RefCell<Self>>) -> Result<(), JsValue> {
        {
            let app = app.clone();
            let worker = app.borrow().worker.clone();
            let cb = Closure::wrap(Box::new(move |event: MessageEvent| {
                let data = event.data();
                app.borrow_mut().on_worker(data);
            }) as Box<dyn FnMut(MessageEvent)>);
            worker.set_onmessage(Some(cb.as_ref().unchecked_ref()));
            cb.forget();
        }
        {
            let app = app.clone();
            let worker = app.borrow().worker.clone();
            let cb = Closure::wrap(Box::new(move |event: JsValue| {
                let message = Reflect::get(&event, &"message".into())
                    .ok()
                    .and_then(|m| m.as_string())
                    .unwrap_or_else(|| "The game worker failed.".to_string());
                app.borrow_mut().notice(&message, "error");
            }) as Box<dyn FnMut(JsValue)>);
            worker.set_onerror(Some(cb.as_ref().unchecked_ref()));
            cb.forget();
        }
        {
            let app = app.clone();
            let canvas = app.borrow().canvas.clone();
            let cb = Closure::wrap(Box::new(move |event: MouseEvent| {
                app.borrow_mut().on_mouse_down(&event);
            }) as Box<dyn FnMut(MouseEvent)>);
            canvas.add_event_listener_with_callback("mousedown", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let canvas = app.borrow().canvas.clone();
            let cb = Closure::wrap(Box::new(move |event: MouseEvent| {
                app.borrow_mut().on_mouse_move(&event);
            }) as Box<dyn FnMut(MouseEvent)>);
            canvas.add_event_listener_with_callback("mousemove", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let canvas = app.borrow().canvas.clone();
            let cb = Closure::wrap(Box::new(move |event: MouseEvent| {
                app.borrow_mut().on_mouse_up(&event);
            }) as Box<dyn FnMut(MouseEvent)>);
            canvas.add_event_listener_with_callback("mouseup", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let canvas = app.borrow().canvas.clone();
            let cb = Closure::wrap(Box::new(move |event: MouseEvent| {
                event.prevent_default();
                event.stop_propagation();
                app.borrow_mut().on_context_menu(&event);
            }) as Box<dyn FnMut(MouseEvent)>);
            canvas.add_event_listener_with_callback("contextmenu", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let canvas = app.borrow().canvas.clone();
            let cb = Closure::wrap(Box::new(move |event: WheelEvent| {
                event.prevent_default();
                app.borrow_mut().on_wheel(&event);
            }) as Box<dyn FnMut(WheelEvent)>);
            canvas.add_event_listener_with_callback("wheel", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let minimap = app.borrow().minimap.clone();
            let cb = Closure::wrap(Box::new(move |event: MouseEvent| {
                app.borrow_mut().on_minimap(&event);
            }) as Box<dyn FnMut(MouseEvent)>);
            minimap.add_event_listener_with_callback("mousedown", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let window = app.borrow().window.clone();
            let cb = Closure::wrap(Box::new(move |event: KeyboardEvent| {
                app.borrow_mut().on_key_down(&event);
            }) as Box<dyn FnMut(KeyboardEvent)>);
            window.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let window = app.borrow().window.clone();
            let cb = Closure::wrap(Box::new(move |event: KeyboardEvent| {
                app.borrow_mut().keys.remove(&event.key().to_ascii_lowercase());
            }) as Box<dyn FnMut(KeyboardEvent)>);
            window.add_event_listener_with_callback("keyup", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let window = app.borrow().window.clone();
            let cb = Closure::wrap(Box::new(move |_event: MouseEvent| {
                let mut app = app.borrow_mut();
                app.drag = None;
                app.pan = None;
            }) as Box<dyn FnMut(MouseEvent)>);
            window.add_event_listener_with_callback("mouseup", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let document = app.borrow().document.clone();
            let cb = Closure::wrap(Box::new(move |event: web_sys::Event| {
                app.borrow_mut().on_click(&event);
            }) as Box<dyn FnMut(web_sys::Event)>);
            document.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        {
            let app = app.clone();
            let input = app
                .borrow()
                .document
                .get_element_by_id("import")
                .and_then(|e| e.dyn_into::<HtmlInputElement>().ok());
            if let Some(input) = input {
                let cb = Closure::wrap(Box::new(move |_event: web_sys::Event| {
                    app.borrow_mut().on_import();
                }) as Box<dyn FnMut(web_sys::Event)>);
                input.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())?;
                cb.forget();
            }
        }
        {
            let app = app.clone();
            let input = app
                .borrow()
                .document
                .get_element_by_id("replay-file")
                .and_then(|e| e.dyn_into::<HtmlInputElement>().ok());
            if let Some(input) = input {
                let cb = Closure::wrap(Box::new(move |_event: web_sys::Event| {
                    app.borrow_mut().on_replay_import();
                }) as Box<dyn FnMut(web_sys::Event)>);
                input.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())?;
                cb.forget();
            }
        }
        {
            let app = app.clone();
            let input = app
                .borrow()
                .document
                .get_element_by_id("replay-timeline")
                .and_then(|e| e.dyn_into::<HtmlInputElement>().ok());
            if let Some(input) = input {
                let preview_app = app.clone();
                let cb = Closure::wrap(Box::new(move |_event: web_sys::Event| {
                    preview_app.borrow_mut().on_replay_timeline_preview();
                }) as Box<dyn FnMut(web_sys::Event)>);
                input.add_event_listener_with_callback("input", cb.as_ref().unchecked_ref())?;
                cb.forget();
                let cb = Closure::wrap(Box::new(move |_event: web_sys::Event| {
                    app.borrow_mut().on_replay_timeline_seek();
                }) as Box<dyn FnMut(web_sys::Event)>);
                input.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref())?;
                cb.forget();
            }
        }
        {
            let app = app.clone();
            let window = app.borrow().window.clone();
            let cb = Closure::wrap(Box::new(move |_event: web_sys::Event| {
                app.borrow_mut().request_save();
            }) as Box<dyn FnMut(web_sys::Event)>);
            window.add_event_listener_with_callback("pagehide", cb.as_ref().unchecked_ref())?;
            cb.forget();
        }
        Ok(())
    }

    fn start_restore(app: &Rc<RefCell<Self>>) {
        let window = app.borrow().window.clone();
        let app = app.clone();
        idb::load_autosave(&window, move |archive| {
            app.borrow_mut().send_init(archive);
        });
    }

    fn send_init(&mut self, archive: Option<Vec<u8>>) {
        let seed = (Math::random() * 4_294_967_295.0) as u64 + 1;
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &"init".into());
        let _ = Reflect::set(&message, &"seed".into(), &JsValue::from_f64(seed as f64));
        let archive_value = match archive {
            Some(bytes) => Uint8Array::from(bytes.as_slice()).into(),
            None => JsValue::NULL,
        };
        let _ = Reflect::set(&message, &"archive".into(), &archive_value);
        let _ = self.worker.post_message(&message);
    }

    fn animate(app: &Rc<RefCell<Self>>) {
        let holder = Rc::new(RefCell::new(None::<Closure<dyn FnMut(f64)>>));
        let app2 = app.clone();
        let holder2 = holder.clone();
        *holder.borrow_mut() = Some(Closure::wrap(Box::new(move |time: f64| {
            let window = app2.borrow().window.clone();
            app2.borrow_mut().frame(time);
            let callback = holder2.borrow();
            if let Some(cb) = callback.as_ref() {
                let _ = window.request_animation_frame(cb.as_ref().unchecked_ref());
            }
        }) as Box<dyn FnMut(f64)>));
        let app3 = app.clone();
        let window = app3.borrow().window.clone();
        let callback = holder.borrow();
        if let Some(cb) = callback.as_ref() {
            let _ = window.request_animation_frame(cb.as_ref().unchecked_ref());
        }
    }

    fn frame(&mut self, time: f64) {
        self.update_canvas_size();
        if self.started && time - self.last_save > AUTOSAVE_INTERVAL_MS && !self.save_pending {
            self.last_save = time;
            self.request_save();
        }
        self.pan_with_keys(time);

        if let Some(view) = self.view.clone() {
            if !self.camera_ready {
                let target = view
                    .buildings
                    .iter()
                    .find(|b| b.owner == 0 && b.kind == "hq")
                    .map(|b| (b.x as f64 + b.width as f64 / 2.0, b.y as f64 + b.height as f64 / 2.0))
                    .or_else(|| {
                        view.tiles.iter().position(|t| t.explored).map(|idx| {
                            let x = (idx % view.map_width as usize) as f64 + 0.5;
                            let y = (idx / view.map_width as usize) as f64 + 0.5;
                            (x, y)
                        })
                    })
                    .unwrap_or((view.map_width as f64 / 2.0, view.map_height as f64 / 2.0));
                let center = render::tile_point(target.0, target.1);
                self.camera.x = center.0;
                self.camera.y = center.1;
                self.camera_ready = true;
            }
            let alpha = if self.previous.is_some() {
                ((time - self.view_time) / 100.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.spread
                .update(&view, self.previous.as_ref(), alpha, time);
            let build_kind = match &self.mode {
                Mode::Build(id) => Some(id.as_str()),
                _ => None,
            };
            let input = RenderInput {
                view: &view,
                previous: self.previous.as_ref(),
                alpha,
                spread: &self.spread,
                selection: &self.selection,
                camera: self.camera,
                hover_tile: self.hover_tile,
                build_kind,
                drag: self.drag,
                canvas_width: self.stage_width,
                canvas_height: self.stage_height,
            };
            let cache = self.terrain.as_ref();
            render::render(&self.ctx, &input, cache);
            if time - self.last_minimap > 100.0 {
                self.last_minimap = time;
                render::render_minimap(
                    &self.minimap,
                    &view,
                    self.camera,
                    self.stage_width,
                    self.stage_height,
                );
            }
        }
        if self.tab == "replay" {
            self.render_replay(time);
        }
    }

    fn render_replay(&mut self, time: f64) {
        let Some(view) = self.replay_view.clone() else { return };
        let cw = self.replay_canvas.client_width().max(1) as f64;
        let ch = self.replay_canvas.client_height().max(1) as f64;
        let dpr = self.window.device_pixel_ratio().max(1.0);
        let want_w = (cw * dpr).round() as u32;
        let want_h = (ch * dpr).round() as u32;
        if self.replay_canvas.width() != want_w || self.replay_canvas.height() != want_h {
            self.replay_canvas.set_width(want_w);
            self.replay_canvas.set_height(want_h);
        }
        render::ensure_terrain_cache(
            self.replay_epoch,
            &view,
            &mut self.replay_terrain,
            &self.document,
        );
        let camera = self.replay_fit_camera(&view, cw, ch);
        let alpha = if self.replay_previous.is_some() {
            ((time - self.replay_time) / 100.0).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.replay_spread
            .update(&view, self.replay_previous.as_ref(), alpha, time);
        let empty = BTreeSet::new();
        let input = RenderInput {
            view: &view,
            previous: self.replay_previous.as_ref(),
            alpha,
            spread: &self.replay_spread,
            selection: &empty,
            camera,
            hover_tile: None,
            build_kind: None,
            drag: None,
            canvas_width: cw,
            canvas_height: ch,
        };
        render::render(&self.replay_ctx, &input, self.replay_terrain.as_ref());
    }

    fn update_canvas_size(&mut self) {
        let cw = self.canvas.client_width().max(1) as f64;
        let ch = self.canvas.client_height().max(1) as f64;
        self.stage_width = cw;
        self.stage_height = ch;
        let dpr = self.window.device_pixel_ratio().max(1.0);
        let want_w = (cw * dpr).round() as u32;
        let want_h = (ch * dpr).round() as u32;
        if self.canvas.width() != want_w || self.canvas.height() != want_h {
            self.canvas.set_width(want_w);
            self.canvas.set_height(want_h);
        }
        if let Some(view) = &self.view {
            render::ensure_terrain_cache(
                self.epoch,
                view,
                &mut self.terrain,
                &self.document,
            );
        }
    }

    fn pan_with_keys(&mut self, _time: f64) {
        let mut dx = 0.0;
        let mut dy = 0.0;
        for key in &self.keys {
            match key.as_str() {
                "arrowleft" => dx -= 10.0,
                "arrowright" => dx += 10.0,
                "arrowup" => dy -= 10.0,
                "arrowdown" => dy += 10.0,
                _ => {}
            }
        }
        if dx != 0.0 || dy != 0.0 {
            self.camera.x += dx / self.camera.zoom;
            self.camera.y += dy / self.camera.zoom;
            self.clamp_camera();
        }
    }

    fn clamp_camera(&mut self) {
        let Some(view) = &self.view else { return };
        let w = view.map_width as f64;
        let h = view.map_height as f64;
        let min_x = -h * render::TILE_W / 2.0 - 160.0;
        let max_x = w * render::TILE_W / 2.0 + 160.0;
        let max_y = (w + h) * render::TILE_H / 2.0 + 160.0;
        self.camera.x = self.camera.x.clamp(min_x, max_x);
        self.camera.y = self.camera.y.clamp(-160.0, max_y);
    }

    // --- worker protocol ------------------------------------------------------------------

    fn on_worker(&mut self, data: JsValue) {
        let kind = Reflect::get(&data, &"type".into())
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        match kind.as_str() {
            "started" | "update" | "result" => {
                self.apply_state(&data);
                if kind == "started" {
                    self.started = true;
                    self.epoch += 1;
                    // Persist the first archive on the next frame; later saves are throttled.
                    self.last_save = -AUTOSAVE_INTERVAL_MS;
                    let resumed = get_bool(&data, "resumed");
                    let error = get_string(&data, "error");
                    if self.view.as_ref().is_some_and(|v| v.phase != "playing") {
                        let defeat = self.view.as_ref().is_some_and(|v| v.phase == "defeat");
                        self.notice(
                            if defeat { "The archived battle ended in defeat. Start a new battle to try again." } else { "The archived battle ended in victory." },
                            "info",
                        );
                    } else if resumed {
                        self.notice("Welcome back, commander. Replayed your saved command queue.", "success");
                    } else if !error.is_empty() {
                        self.notice(&format!("Could not replay the saved battle ({error}); started a fresh one."), "warning");
                    } else {
                        self.notice("Battle ready. Workers selected: mine gold, build up, and destroy the enemy HQ.", "success");
                    }
                    if self.view.as_ref().is_some_and(|v| v.phase == "playing") {
                        self.select_workers();
                    }
                }
                if kind == "update" {
                    let notes = get_strings(&data, "notes");
                    if let Some(last) = notes.last() {
                        let tone = if last.contains("fallen") || last.contains("destroyed") { "warning" } else { "success" };
                        self.notice(last, tone);
                    }
                }
                if kind == "result" {
                    self.on_action_result(&data);
                }
            }
            "actionError" => {
                self.save_pending = false;
                let message = get_string(&data, "message");
                self.notice(&message, "error");
            }
            "error" => {
                self.save_pending = false;
                let message = get_string(&data, "message");
                self.notice(&message, "error");
            }
            "archive" => {
                if let Some(bytes) = get_bytes(&data, "bytes") {
                    self.last_archive_bytes = Some(bytes.len());
                    idb::store_autosave(&self.window, &bytes);
                    if self.export_requested {
                        download_bytes(&bytes, "boswars-session.wgqi");
                        self.export_requested = false;
                        self.notice(
                            &format!(
                                "Portable archive exported: {} commands, {} bytes.",
                                j_u64(self.state.as_ref().unwrap_or(&Value::Null), "commands"),
                                bytes.len()
                            ),
                            "success",
                        );
                    }
                }
                self.save_pending = false;
            }
            "upload" => {
                if let Some(bytes) = get_bytes(&data, "bytes") {
                    self.last_upload_bytes = Some(bytes.len());
                    download_bytes(&bytes, "boswars-upload.wgqi");
                    self.notice(
                        &format!("Compact server upload downloaded: {} bytes, no bundled artifacts.", bytes.len()),
                        "success",
                    );
                }
            }
            "replay" => self.on_replay_message(&data),
            "replayError" => {
                self.replay_playing = false;
                let message = get_string(&data, "message");
                self.notice(&message, "error");
                self.refresh_ui();
            }
            _ => {}
        }
        self.refresh_ui();
    }

    fn apply_state(&mut self, data: &JsValue) {
        if let Some(state) = Reflect::get(data, &"state".into()).ok().and_then(|v| v.as_string()) {
            match serde_json::from_str::<Value>(&state) {
                Ok(v) => self.state = Some(v),
                Err(e) => self.notice(&format!("Could not parse session state: {e}"), "error"),
            }
        }
        if let Some(bytes) = get_bytes(data, "game") {
            match GameView::from_bytes(&bytes) {
                Ok(view) => {
                    let width_changed = self.view.as_ref().is_none_or(|v| v.map_width != view.map_width || v.map_height != view.map_height);
                    if width_changed {
                        self.epoch += 1;
                    }
                    if self.view.is_some() {
                        self.previous = self.view.take();
                    }
                    self.view = Some(view);
                    self.view_time = self.window.performance().map(|p| p.now()).unwrap_or(0.0);
                }
                Err(e) => self.notice(&format!("The guest returned an unreadable game view: {e}"), "error"),
            }
        }
        if let Some(time) = self.window.performance().map(|p| p.now()) {
            if self.view_time == 0.0 {
                self.view_time = time;
            }
        }
    }

    fn on_action_result(&mut self, data: &JsValue) {
        let method = get_string(data, "method");
        let result = Reflect::get(data, &"result".into())
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        let parsed: Option<Value> = if result.is_empty() {
            None
        } else {
            serde_json::from_str(&result).ok()
        };
        match method.as_str() {
            "validate" => {
                if let Some(v) = parsed {
                    let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
                    let message = v
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("Validation finished.")
                        .to_string();
                    if let Some(size) = v.get("uploadBytes").and_then(|n| n.as_u64()) {
                        self.last_upload_bytes = Some(size as usize);
                    }
                    self.validation = Some(v);
                    self.notice(&message, if ok { "success" } else { "error" });
                    self.set_tab("queue");
                }
            }
            "newSession" => {
                self.selected_resource = None;
                self.mode = Mode::Normal;
                self.camera_ready = false;
                self.epoch += 1;
                self.terrain = None;
                self.spread = UnitSpread::default();
                self.validation = None;
                self.last_upload_bytes = None;
                self.last_archive_bytes = None;
                self.set_running(true);
                self.select_workers();
                self.notice("A new sector. Workers selected; mine gold and build up.", "info");
            }
            "loadArchive" => {
                self.selected_resource = None;
                self.mode = Mode::Normal;
                self.camera_ready = false;
                self.epoch += 1;
                self.terrain = None;
                self.spread = UnitSpread::default();
                self.validation = None;
                self.last_upload_bytes = None;
                self.select_workers();
                self.notice("Archive replayed on a fresh sequencer.", "success");
            }
            _ => {
                if let Some(v) = parsed {
                    let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
                    let message = v
                        .get("message")
                        .and_then(|m| m.as_str())
                        .unwrap_or(if ok { "Order acknowledged." } else { "The order was rejected." });
                    self.notice(message, if ok { "success" } else { "warning" });
                }
            }
        }
    }

    fn post_replay(&self, kind: &str, fields: &[(&str, JsValue)]) {
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &kind.into());
        for (key, value) in fields {
            let _ = Reflect::set(&message, &(*key).into(), value);
        }
        let _ = self.worker.post_message(&message);
    }

    fn on_replay_message(&mut self, data: &JsValue) {
        let kind = get_string(data, "kind");
        let summary = get_string(data, "summary");
        let parsed: Option<Value> = serde_json::from_str(&summary).ok();
        if let Some(summary) = &parsed {
            self.replay_loaded = summary.get("loaded").and_then(|v| v.as_bool()).unwrap_or(false);
            self.replay_tick = j_u64(summary, "tick");
            self.replay_max_tick = j_u64(summary, "maxTick");
            self.replay_commands = j_u64(summary, "commands");
            self.replay_checkpoints = j_u64(summary, "checkpoints");
            if summary.get("archive").and_then(|v| v.as_bool()).unwrap_or(false) {
                self.replay_kind = "portable archive".to_string();
            } else if self.replay_loaded {
                self.replay_kind = "compact server upload".to_string();
            }
            self.replay_kind = match self.replay_source.as_str() {
                "session" => "current session · commands only".to_string(),
                "demo" => "bundled demo · portable archive".to_string(),
                _ => self.replay_kind.clone(),
            };
        }
        if let Some(bytes) = get_bytes(data, "game") {
            match GameView::from_bytes(&bytes) {
                Ok(view) => {
                    if kind == "tick" {
                        self.replay_previous = self.replay_view.take();
                        self.replay_view = Some(view);
                    } else {
                        self.replay_view = Some(view);
                        self.replay_previous = None;
                    }
                    self.replay_time =
                        self.window.performance().map(|p| p.now()).unwrap_or(0.0);
                }
                Err(e) => self.notice(&format!("The replay returned an unreadable view: {e}"), "error"),
            }
        }
        match kind.as_str() {
            "loaded" => {
                self.replay_epoch += 1;
                self.replay_terrain = None;
                self.replay_spread = UnitSpread::default();
                self.replay_playing = false;
                self.set_running(false);
                self.set_tab("replay");
                let checkpoints = if self.replay_checkpoints == 1 {
                    "checkpoint"
                } else {
                    "checkpoints"
                };
                self.notice(
                    &format!(
                        "Replay loaded: {} commands across {} ticks, {} {}.",
                        self.replay_commands, self.replay_max_tick, self.replay_checkpoints, checkpoints
                    ),
                    "success",
                );
            }
            "tick" => {}
            "seek" => {
                self.replay_playing = false;
            }
            "paused" => {
                self.replay_playing = false;
            }
            _ => {}
        }
        self.refresh_ui();
    }

    fn watch_session_replay(&mut self) {
        if self.state.is_none() {
            self.notice("The session is still starting…", "info");
            return;
        }
        self.replay_name = "This session".to_string();
        self.replay_source = "session".to_string();
        self.replay_playing = false;
        self.set_running(false);
        self.set_tab("replay");
        self.notice("Preparing this session's replay…", "info");
        self.post_replay("replaySession", &[]);
    }

    fn watch_demo_replay(&mut self) {
        if self.state.is_none() {
            self.notice("The session is still starting…", "info");
            return;
        }
        self.replay_name = "Demo replay".to_string();
        self.replay_source = "demo".to_string();
        self.replay_playing = false;
        self.set_running(false);
        self.set_tab("replay");
        self.notice("Loading the demo replay…", "info");
        self.post_replay("replayDemo", &[]);
    }

    fn on_replay_import(&mut self) {
        let Some(input) = self
            .document
            .get_element_by_id("replay-file")
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(files) = input.files() else { return };
        let Some(file) = files.get(0) else { return };
        self.replay_name = file.name();
        self.replay_source = "file".to_string();
        input.set_value("");
        self.notice("Preparing the replay timeline…", "info");
        self.set_running(false);
        let worker = self.worker.clone();
        spawn_local(async move {
            match JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => {
                    let bytes = Uint8Array::new(&buffer).to_vec();
                    let message = Object::new();
                    let _ = Reflect::set(&message, &"type".into(), &"replayLoad".into());
                    let _ = Reflect::set(
                        &message,
                        &"bytes".into(),
                        &Uint8Array::from(bytes.as_slice()).into(),
                    );
                    let _ = worker.post_message(&message);
                }
                Err(e) => {
                    let message = Object::new();
                    let _ = Reflect::set(&message, &"type".into(), &"replayError".into());
                    let _ = Reflect::set(
                        &message,
                        &"message".into(),
                        &JsValue::from_str(&format!("Could not read the replay: {e:?}")),
                    );
                    let _ = worker.post_message(&message);
                }
            }
        });
    }

    fn replay_slider(&self) -> Option<HtmlInputElement> {
        self.document
            .get_element_by_id("replay-timeline")
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
    }

    fn on_replay_timeline_preview(&mut self) {
        let Some(slider) = self.replay_slider() else { return };
        let tick = slider.value().parse::<u64>().unwrap_or(0);
        set_text(&self.document, "replay-tick", &format!("tick {tick}"));
    }

    fn on_replay_timeline_seek(&mut self) {
        let Some(slider) = self.replay_slider() else { return };
        let tick = slider.value().parse::<u64>().unwrap_or(0);
        self.replay_playing = false;
        let fields = [("tick", JsValue::from_f64(tick as f64))];
        self.post_replay("replaySeek", &fields);
        self.post_replay("replayPlay", &[("playing", JsValue::FALSE), ("speed", JsValue::from_f64(self.replay_speed as f64))]);
    }

    fn replay_seek(&mut self, tick: u64) {
        if !self.replay_loaded {
            self.notice("Open a replay first.", "info");
            return;
        }
        self.replay_playing = false;
        self.post_replay("replaySeek", &[("tick", JsValue::from_f64(tick as f64))]);
    }

    fn replay_toggle(&mut self) {
        if !self.replay_loaded {
            self.notice("Open a replay first.", "info");
            return;
        }
        let play = !self.replay_playing;
        if play && self.replay_tick >= self.replay_max_tick {
            self.replay_seek(0);
        }
        self.replay_playing = play;
        self.post_replay(
            "replayPlay",
            &[
                ("playing", JsValue::from_bool(play)),
                ("speed", JsValue::from_f64(self.replay_speed as f64)),
            ],
        );
        self.refresh_ui();
    }

    fn replay_set_speed(&mut self, speed: u64) {
        self.replay_speed = speed.clamp(1, 8);
        self.post_replay(
            "replayPlay",
            &[
                ("playing", JsValue::from_bool(self.replay_playing)),
                ("speed", JsValue::from_f64(self.replay_speed as f64)),
            ],
        );
        self.refresh_ui();
    }

    fn replay_fit_camera(&self, view: &GameView, width: f64, height: f64) -> Camera {
        let map_w = view.map_width as f64;
        let map_h = view.map_height as f64;
        let world_w = (map_w + map_h) * render::TILE_W / 2.0;
        let world_h = (map_w + map_h) * render::TILE_H / 2.0;
        let zoom = (width / world_w.max(1.0))
            .min(height / world_h.max(1.0))
            .clamp(0.2, 1.9)
            * 0.94;
        let center = render::tile_point(map_w / 2.0, map_h / 2.0);
        Camera {
            x: center.0,
            y: center.1,
            zoom,
        }
    }

    fn update_replay_ui(&mut self) {
        let Some(view) = &self.replay_view else {
            if let Some(el) = self.document.get_element_by_id("replay-empty").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
                el.set_hidden(false);
            }
            if let Some(el) = self.document.get_element_by_id("replay-hud").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
                el.set_hidden(true);
            }
            return;
        };
        if let Some(el) = self.document.get_element_by_id("replay-empty").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            el.set_hidden(true);
        }
        if let Some(el) = self.document.get_element_by_id("replay-hud").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            el.set_hidden(false);
        }
        let title = if self.replay_name.is_empty() {
            "Replay".to_string()
        } else {
            self.replay_name.clone()
        };
        set_text(&self.document, "replay-title", &title);
        set_text(
            &self.document,
            "replay-subtitle",
            &format!(
                "{} · read-only · does not change the live command queue",
                if self.replay_kind.is_empty() { "replay" } else { &self.replay_kind }
            ),
        );
        set_text(&self.document, "replay-phase", &format!("phase · {}", view.phase));
        set_text(
            &self.document,
            "replay-playback",
            if self.replay_playing { "playing" } else { "paused" },
        );
        set_text(
            &self.document,
            "replay-clock",
            &format_clock_ticks(self.replay_tick),
        );
        let checkpoints = if self.replay_checkpoints == 1 {
            "checkpoint"
        } else {
            "checkpoints"
        };
        set_text(
            &self.document,
            "replay-info",
            &format!(
                "{} commands · {} {}",
                self.replay_commands, self.replay_checkpoints, checkpoints
            ),
        );
        set_text(&self.document, "replay-play", if self.replay_playing { "⏸ Pause" } else { "▶ Play" });
        if let Some(slider) = self.replay_slider() {
            let _ = slider.set_max(&self.replay_max_tick.to_string());
            let _ = slider.set_value(&self.replay_tick.to_string());
        }
        set_text(&self.document, "replay-tick", &format!("tick {}", self.replay_tick));
        set_text(&self.document, "replay-max-tick", &format!("tick {}", self.replay_max_tick));
        if let Ok(buttons) = self.document.query_selector_all("[data-act='replay-speed']") {
            for i in 0..buttons.length() {
                if let Some(el) = buttons.get(i).and_then(|e| e.dyn_into::<Element>().ok()) {
                    let on = el.get_attribute("data-speed").and_then(|s| s.parse::<u64>().ok()) == Some(self.replay_speed);
                    let _ = el.set_class_name(if on { "on" } else { "" });
                }
            }
        }
        let stats = [
            ("Commands", self.replay_commands.to_string()),
            ("Tick span", format!("{} / {}", self.replay_tick, self.replay_max_tick)),
            ("Last event view", view.tick.to_string()),
            ("Phase", view.phase.clone()),
            ("Checkpoints", self.replay_checkpoints.to_string()),
            ("Kind", if self.replay_kind.is_empty() { "—".into() } else { self.replay_kind.clone() }),
        ];
        let mut html = String::new();
        for (key, value) in stats {
            html.push_str(&format!("<dt>{key}</dt><dd>{}</dd>", esc(&value)));
        }
        set_html(&self.document, "replay-stats", &html);
    }

    fn post_action(&self, method: &str, args: Array) {
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &"action".into());
        let _ = Reflect::set(&message, &"method".into(), &method.into());
        let _ = Reflect::set(&message, &"args".into(), &args.into());
        let _ = self.worker.post_message(&message);
    }

    fn post_simple(&self, kind: &str) {
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &kind.into());
        let _ = self.worker.post_message(&message);
    }

    fn request_save(&mut self) {
        if !self.started || self.save_pending {
            return;
        }
        self.save_pending = true;
        self.post_simple("exportArchive");
    }

    // --- input ----------------------------------------------------------------------------

    fn canvas_pos(&self, event: &MouseEvent) -> (f64, f64) {
        let rect = self.canvas.get_bounding_client_rect();
        (
            event.client_x() as f64 - rect.left(),
            event.client_y() as f64 - rect.top(),
        )
    }

    fn on_mouse_down(&mut self, event: &MouseEvent) {
        let pos = self.canvas_pos(event);
        self.mouse = pos;
        match event.button() {
            0 => {
                self.drag_start = pos;
                self.drag = Some(DragBox { start: pos, current: pos });
            }
            1 => {
                event.prevent_default();
                self.pan = Some(pos);
            }
            _ => {}
        }
        self.update_hover(pos);
    }

    fn on_mouse_move(&mut self, event: &MouseEvent) {
        let pos = self.canvas_pos(event);
        self.mouse = pos;
        if let Some(pan) = self.pan {
            let dx = pos.0 - pan.0;
            let dy = pos.1 - pan.1;
            self.camera.x -= dx / self.camera.zoom;
            self.camera.y -= dy / self.camera.zoom;
            self.pan = Some(pos);
            self.clamp_camera();
        } else if let Some(drag) = &mut self.drag {
            drag.current = pos;
        }
        self.update_hover(pos);
    }

    fn update_hover(&mut self, pos: (f64, f64)) {
        let (tx, ty) = render::tile_from_screen(self.camera, self.stage_width, self.stage_height, pos);
        let tile = (tx.floor(), ty.floor());
        if let Some(view) = &self.view {
            if tile.0 >= 0.0 && tile.1 >= 0.0 && tile.0 < view.map_width as f64 && tile.1 < view.map_height as f64 {
                self.hover_tile = Some((tile.0 as u32, tile.1 as u32));
                return;
            }
        }
        self.hover_tile = None;
    }

    fn on_mouse_up(&mut self, event: &MouseEvent) {
        let pos = self.canvas_pos(event);
        self.mouse = pos;
        if self.pan.is_some() {
            self.pan = None;
            return;
        }
        let Some(mut drag) = self.drag.take() else { return };
        drag.current = pos;
        let dist = (drag.current.0 - drag.start.0).hypot(drag.current.1 - drag.start.1);
        if event.button() == 0 {
            if dist > 6.0 {
                self.box_select(drag);
            } else {
                self.on_left_click(pos, event.shift_key());
            }
        }
        self.drag = None;
    }

    fn on_context_menu(&mut self, event: &MouseEvent) {
        let pos = self.canvas_pos(event);
        self.mouse = pos;
        self.on_right_click(pos);
    }

    fn on_wheel(&mut self, event: &WheelEvent) {
        let pos = self.canvas_pos(event);
        let before = render::world_from_screen(self.camera, self.stage_width, self.stage_height, pos);
        let factor = if event.delta_y() > 0.0 { 0.9 } else { 1.1 };
        self.camera.zoom = (self.camera.zoom * factor).clamp(0.55, 1.9);
        let after = render::world_from_screen(self.camera, self.stage_width, self.stage_height, pos);
        self.camera.x += before.0 - after.0;
        self.camera.y += before.1 - after.1;
        self.clamp_camera();
    }

    fn on_minimap(&mut self, event: &MouseEvent) {
        let Some(view) = self.view.clone() else { return };
        let rect = self.minimap.get_bounding_client_rect();
        let px = (event.client_x() as f64 - rect.left()) / rect.width().max(1.0)
            * self.minimap.width() as f64;
        let py = (event.client_y() as f64 - rect.top()) / rect.height().max(1.0)
            * self.minimap.height() as f64;
        let (tx, ty) = render::minimap_tile_at(
            &view,
            self.minimap.width() as f64,
            self.minimap.height() as f64,
            (px, py),
        );
        if tx < 0.0 || ty < 0.0 || tx >= view.map_width as f64 || ty >= view.map_height as f64 {
            return;
        }
        let tx = tx.clamp(0.0, view.map_width as f64 - 0.5);
        let ty = ty.clamp(0.0, view.map_height as f64 - 0.5);
        render::center_camera_on_tile(&mut self.camera, tx, ty);
        self.clamp_camera();
        self.refresh_ui();
    }

    fn on_key_down(&mut self, event: &KeyboardEvent) {
        let key = event.key();
        let lower = key.to_ascii_lowercase();
        if matches!(lower.as_str(), "arrowleft" | "arrowright" | "arrowup" | "arrowdown") {
            // A focused slider owns its arrow keys so the browser can step the timeline.
            let on_range = event
                .target()
                .and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
                .is_some_and(|input| input.type_() == "range");
            if on_range {
                return;
            }
            self.keys.insert(lower.clone());
            event.prevent_default();
            return;
        }
        if event.ctrl_key() || event.meta_key() || event.alt_key() {
            if event.ctrl_key() && lower == "a" {
                event.prevent_default();
                self.select_army();
            }
            return;
        }
        let handled = match key.as_str() {
            "Escape" => {
                self.mode = Mode::Normal;
                self.selection.clear();
                self.selected_resource = None;
                true
            }
            " " => {
                if self.tab == "replay" {
                    self.replay_toggle();
                } else {
                    self.toggle_pause();
                }
                true
            }
            "F1" => {
                self.set_tab("battle");
                true
            }
            "F2" => {
                self.set_tab("queue");
                true
            }
            "F3" => {
                self.set_tab("replay");
                true
            }
            "a" | "s" | "h" | "v" | "c" | "x" if self.tab == "replay" => {
                // The replay is read-only; do not forward live-game shortcuts to the session.
                true
            }
            "Tab" => {
                self.set_tab(match self.tab.as_str() {
                    "battle" => "queue",
                    "queue" => "replay",
                    _ => "battle",
                });
                true
            }
            "1" => {
                if self.tab == "replay" {
                    self.replay_set_speed(1);
                } else {
                    self.set_speed(1);
                }
                true
            }
            "2" => {
                if self.tab == "replay" {
                    self.replay_set_speed(2);
                } else {
                    self.set_speed(2);
                }
                true
            }
            "3" => {
                if self.tab == "replay" {
                    self.replay_set_speed(4);
                } else {
                    self.set_speed(4);
                }
                true
            }
            "4" => {
                if self.tab == "replay" {
                    self.replay_set_speed(8);
                } else {
                    self.set_speed(8);
                }
                true
            }
            "a" => {
                self.begin_attack_move();
                true
            }
            "s" => {
                self.stop_selected();
                true
            }
            "h" => {
                self.harvest_selected();
                true
            }
            "v" => {
                self.post_action("validate", Array::new());
                true
            }
            "c" => {
                self.post_action("snapshot", Array::new());
                true
            }
            "x" => {
                self.new_game();
                true
            }
            "+" | "=" => {
                self.camera.zoom = (self.camera.zoom * 1.15).clamp(0.55, 1.9);
                true
            }
            "-" | "_" => {
                self.camera.zoom = (self.camera.zoom * 0.87).clamp(0.55, 1.9);
                true
            }
            _ => false,
        };
        if handled {
            event.prevent_default();
        }
    }

    fn on_click(&mut self, event: &web_sys::Event) {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        let Ok(Some(element)) = target.closest("[data-act]") else {
            return;
        };
        let act = element.get_attribute("data-act").unwrap_or_default();
        match act.as_str() {
            "tab" => {
                let tab = element.get_attribute("data-tab").unwrap_or_else(|| "battle".to_string());
                self.set_tab(&tab);
            }
            "speed" => {
                let speed = element
                    .get_attribute("data-speed")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(1);
                self.set_speed(speed);
            }
            "pause" => self.toggle_pause(),
            "attack-move" => self.begin_attack_move(),
            "stop" => self.stop_selected(),
            "harvest" => self.harvest_selected(),
            "select-army" => self.select_army(),
            "validate" => self.post_action("validate", Array::new()),
            "snapshot" => self.post_action("snapshot", Array::new()),
            "export" => {
                self.export_requested = true;
                self.save_pending = true;
                self.post_simple("exportArchive");
            }
            "export-upload" => {
                self.post_simple("exportUpload");
            }
            "watch-replay" => self.watch_session_replay(),
            "demo-replay" => self.watch_demo_replay(),
            "import" => {
                if let Some(input) = self
                    .document
                    .get_element_by_id("import")
                    .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
                {
                    input.click();
                }
            }
            "overlay" => {
                let id = element.get_attribute("data-overlay").or_else(|| self.next_overlay());
                if let Some(id) = id {
                    let args = Array::new();
                    args.push(&id.into());
                    self.post_action("applyOverlay", args);
                } else {
                    self.notice("Every live-ops overlay is already active.", "info");
                }
            }
            "replay-start" => self.replay_seek(0),
            "replay-back" => self.replay_seek(self.replay_tick.saturating_sub(50)),
            "replay-forward" => {
                let target = self.replay_tick.saturating_add(50).min(self.replay_max_tick);
                self.replay_seek(target);
            }
            "replay-end" => self.replay_seek(self.replay_max_tick),
            "replay-play" => self.replay_toggle(),
            "replay-speed" => {
                let speed = element
                    .get_attribute("data-speed")
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(1);
                self.replay_set_speed(speed);
            }
            "new" => self.new_game(),
            "build" => {
                if let Some(id) = element.get_attribute("data-building") {
                    self.mode = Mode::Build(id.clone());
                    self.notice(&format!("Place the {id}. Left-click a tile, right-click or Esc cancels."), "info");
                }
            }
            "train" => {
                if let (Some(building), Some(unit)) = (
                    element.get_attribute("data-building").and_then(|s| s.parse::<u32>().ok()),
                    element.get_attribute("data-unit"),
                ) {
                    let count = element
                        .get_attribute("data-count")
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(1);
                    let args = Array::new();
                    args.push(&building.into());
                    args.push(&unit.into());
                    args.push(&count.into());
                    self.post_action("trainUnits", args);
                }
            }
            "cancel" => {
                if let Some(building) = element
                    .get_attribute("data-building")
                    .and_then(|s| s.parse::<u32>().ok())
                {
                    let slot = element
                        .get_attribute("data-slot")
                        .and_then(|s| s.parse::<u32>().ok());
                    let args = Array::new();
                    args.push(&building.into());
                    match slot {
                        Some(slot) => {
                            args.push(&slot.into());
                        }
                        None => {
                            args.push(&JsValue::NULL);
                        }
                    }
                    self.post_action("cancelProduction", args);
                }
            }
            "rally" => {
                if let Some(building) = element
                    .get_attribute("data-building")
                    .and_then(|s| s.parse::<u32>().ok())
                {
                    self.notice(&format!("Right-click the ground to set the rally point for #{building}."), "info");
                }
            }
            "unselect" => {
                self.selection.clear();
                self.selected_resource = None;
            }
            _ => {}
        }
        self.refresh_ui();
    }

    fn on_left_click(&mut self, pos: (f64, f64), shift: bool) {
        match self.mode.clone() {
            Mode::Build(kind) => {
                self.place_building(&kind, pos);
                return;
            }
            Mode::AttackMove => {
                self.attack_move_to(pos);
                return;
            }
            Mode::Normal => {}
        }
        match self.hit_test(pos) {
            Some(Hit::Unit(id)) | Some(Hit::Building(id)) => {
                self.selected_resource = None;
                if shift {
                    if !self.selection.remove(&id) {
                        self.selection.insert(id);
                    }
                } else {
                    self.selection.clear();
                    self.selection.insert(id);
                }
            }
            Some(Hit::Resource(id)) => {
                self.selected_resource = Some(id);
            }
            _ => {
                if !shift {
                    self.selection.clear();
                    self.selected_resource = None;
                }
            }
        }
        self.refresh_ui();
    }

    fn box_select(&mut self, drag: DragBox) {
        let (Some(view), stage_w, stage_h, camera) =
            (self.view.as_ref(), self.stage_width, self.stage_height, self.camera)
        else {
            return;
        };
        let x0 = drag.start.0.min(drag.current.0);
        let x1 = drag.start.0.max(drag.current.0);
        let y0 = drag.start.1.min(drag.current.1);
        let y1 = drag.start.1.max(drag.current.1);
        self.selection.clear();
        self.selected_resource = None;
        for (unit, screen) in
            render::unit_screen_positions(&self.spread, camera, stage_w, stage_h, view)
        {
            if unit.owner != 0 {
                continue;
            }
            if screen.0 >= x0 && screen.0 <= x1 && screen.1 >= y0 - 12.0 && screen.1 <= y1 + 10.0 {
                self.selection.insert(unit.id);
            }
        }
        self.refresh_ui();
    }

    fn on_right_click(&mut self, pos: (f64, f64)) {
        if !matches!(self.mode, Mode::Normal) {
            self.mode = Mode::Normal;
            self.refresh_ui();
            return;
        }
        let Some(_) = &self.view else { return };
        match self.hit_test(pos) {
            Some(Hit::Unit(id)) | Some(Hit::Building(id)) => {
                let target = self
                    .view
                    .as_ref()
                    .and_then(|v| {
                        v.units.iter().find(|u| u.id == id).map(|u| u.owner)
                            .or_else(|| v.buildings.iter().find(|b| b.id == id).map(|b| b.owner))
                    })
                    .unwrap_or(0);
                if target == 1 {
                    self.issue_attack(id);
                } else if self.selection.is_empty() {
                    self.selection.insert(id);
                    self.selected_resource = None;
                } else {
                    self.issue_move(pos);
                }
            }
            Some(Hit::Resource(id)) => {
                let kind = self
                    .view
                    .as_ref()
                    .and_then(|v| v.resources.iter().find(|r| r.id == id))
                    .map(|r| r.kind.clone())
                    .unwrap_or_default();
                if kind == "gold" {
                    self.issue_harvest(id);
                } else {
                    self.notice("Oil is pumped by an Oil Derrick. Select a worker and build one on the oil field.", "info");
                }
            }
            Some(Hit::Ground) | None => {
                if self.selected_building().is_some() && self.selection_has_no_units() {
                    self.issue_rally(pos);
                } else {
                    self.issue_move(pos);
                }
            }
        }
        self.refresh_ui();
    }

    fn tile_at(&self, pos: (f64, f64)) -> (u32, u32) {
        let (tx, ty) = render::tile_from_screen(self.camera, self.stage_width, self.stage_height, pos);
        (tx.floor().max(0.0) as u32, ty.floor().max(0.0) as u32)
    }

    fn hit_test(&self, pos: (f64, f64)) -> Option<Hit> {
        let view = self.view.as_ref()?;
        let mut best: Option<(f64, u32)> = None;
        for (unit, screen) in render::unit_screen_positions(
            &self.spread,
            self.camera,
            self.stage_width,
            self.stage_height,
            view,
        ) {
            let distance = (screen.0 - pos.0).hypot(screen.1 - (pos.1 + 6.0));
            if distance < 20.0 * self.camera.zoom {
                if best.is_none_or(|(d, _)| distance < d) {
                    best = Some((distance, unit.id));
                }
            }
        }
        if let Some((_, id)) = best {
            return Some(Hit::Unit(id));
        }
        let (tx, ty) = self.tile_at(pos);
        if let Some(b) = view.buildings.iter().find(|b| {
            tx >= b.x && tx < b.x + b.width && ty >= b.y && ty < b.y + b.height
        }) {
            return Some(Hit::Building(b.id));
        }
        if let Some(r) = view.resources.iter().find(|r| r.x == tx && r.y == ty) {
            return Some(Hit::Resource(r.id));
        }
        Some(Hit::Ground)
    }

    fn update_hover_after_action(&mut self) {
        let pos = self.mouse;
        self.update_hover(pos);
    }

    // --- orders ---------------------------------------------------------------------------

    fn selected_units(&self) -> Vec<&UnitView> {
        let Some(view) = &self.view else { return Vec::new() };
        view.units
            .iter()
            .filter(|u| self.selection.contains(&u.id) && u.owner == 0)
            .collect()
    }

    fn selected_building(&self) -> Option<&BuildingView> {
        let view = self.view.as_ref()?;
        if self.selection.len() != 1 {
            return None;
        }
        let id = *self.selection.iter().next()?;
        view.buildings.iter().find(|b| b.id == id)
    }

    fn selection_has_no_units(&self) -> bool {
        self.selection_units_empty()
    }

    fn selection_units_empty(&self) -> bool {
        let Some(view) = &self.view else { return true };
        !view.units.iter().any(|u| self.selection.contains(&u.id) && u.owner == 0)
    }

    fn selected_ids_array(&self) -> Array {
        let arr = Array::new();
        for id in &self.selection {
            arr.push(&(*id).into());
        }
        arr
    }

    fn issue_move(&mut self, pos: (f64, f64)) {
        if self.selected_units().is_empty() {
            self.notice("Select some units first.", "info");
            return;
        }
        let (x, y) = self.tile_at(pos);
        let args = Array::new();
        args.push(&self.selected_ids_array().into());
        args.push(&x.into());
        args.push(&y.into());
        self.post_action("moveUnits", args);
    }

    fn issue_attack(&mut self, target: u32) {
        let args = Array::new();
        args.push(&self.selected_ids_array().into());
        args.push(&target.into());
        self.post_action("attackUnits", args);
    }

    fn issue_harvest(&mut self, resource: u32) {
        let workers: Vec<u32> = self
            .selected_units()
            .iter()
            .filter(|u| u.kind == "worker")
            .map(|u| u.id)
            .collect();
        if workers.is_empty() {
            self.notice("Select at least one worker to mine gold.", "info");
            return;
        }
        let args = Array::new();
        let ids = Array::new();
        for id in workers {
            ids.push(&id.into());
        }
        args.push(&ids.into());
        args.push(&resource.into());
        self.post_action("harvestResources", args);
    }

    fn issue_rally(&mut self, pos: (f64, f64)) {
        let Some(building) = self.selected_building().map(|b| b.id) else {
            return;
        };
        let (x, y) = self.tile_at(pos);
        let args = Array::new();
        args.push(&building.into());
        args.push(&x.into());
        args.push(&y.into());
        self.post_action("setRally", args);
    }

    fn place_building(&mut self, kind: &str, pos: (f64, f64)) {
        let workers: Vec<u32> = self
            .selected_units()
            .iter()
            .filter(|u| u.kind == "worker")
            .map(|u| u.id)
            .collect();
        let Some(worker) = workers.first().copied() else {
            self.notice("Select a worker first.", "warning");
            self.mode = Mode::Normal;
            return;
        };
        let (x, y) = self.tile_at(pos);
        let args = Array::new();
        args.push(&worker.into());
        args.push(&JsValue::from_str(kind));
        args.push(&x.into());
        args.push(&y.into());
        self.post_action("buildBuilding", args);
        self.mode = Mode::Normal;
        self.update_hover_after_action();
    }

    fn attack_move_to(&mut self, pos: (f64, f64)) {
        let (x, y) = self.tile_at(pos);
        let ids = Array::new();
        let mut count = 0;
        if let Some(view) = &self.view {
            let attacker_kinds: HashSet<String> = view
                .unit_types
                .iter()
                .filter(|d| d.can_attack)
                .map(|d| d.id.clone())
                .collect();
            for unit in view.units.iter().filter(|u| self.selection.contains(&u.id) && u.owner == 0) {
                if attacker_kinds.contains(&unit.kind) {
                    ids.push(&unit.id.into());
                    count += 1;
                }
            }
        }
        if count == 0 {
            self.notice("Select combat units to attack-move.", "info");
        } else {
            let args = Array::new();
            args.push(&ids.into());
            args.push(&x.into());
            args.push(&y.into());
            self.post_action("attackMoveUnits", args);
        }
        self.mode = Mode::Normal;
    }

    fn begin_attack_move(&mut self) {
        if self.selected_units().is_empty() {
            self.notice("Select combat units first.", "info");
            return;
        }
        self.mode = Mode::AttackMove;
        self.notice("Attack-move: left-click a destination. Right-click or Esc cancels.", "info");
        self.refresh_ui();
    }

    fn stop_selected(&mut self) {
        if self.selection.is_empty() {
            self.notice("Nothing selected.", "info");
            return;
        }
        let args = Array::new();
        args.push(&self.selected_ids_array().into());
        self.post_action("stopUnits", args);
    }

    fn harvest_selected(&mut self) {
        let Some(view) = &self.view else { return };
        let workers = self
            .selected_units()
            .iter()
            .filter(|u| u.kind == "worker")
            .count();
        if workers == 0 {
            self.notice("Select one or more workers to mine gold.", "info");
            return;
        }
        let origin = self
            .selected_units()
            .first()
            .map(|u| (u.x, u.y))
            .unwrap_or((0.0, 0.0));
        let resource = view
            .resources
            .iter()
            .filter(|r| r.kind == "gold")
            .min_by(|a, b| {
                let da = (a.x as f64 - origin.0).powi(2) + (a.y as f64 - origin.1).powi(2);
                let db = (b.x as f64 - origin.0).powi(2) + (b.y as f64 - origin.1).powi(2);
                da.total_cmp(&db)
            })
            .map(|r| r.id);
        if let Some(id) = resource {
            self.issue_harvest(id);
        } else {
            self.notice("No gold field is visible.", "warning");
        }
    }

    fn select_workers(&mut self) {
        let Some(view) = &self.view else { return };
        self.selection.clear();
        for unit in &view.units {
            if unit.owner == 0 && unit.kind == "worker" {
                self.selection.insert(unit.id);
            }
        }
        self.selected_resource = None;
        self.refresh_ui();
    }

    fn select_army(&mut self) {
        let Some(view) = &self.view else { return };
        let attackers: HashSet<String> = view
            .unit_types
            .iter()
            .filter(|d| d.can_attack)
            .map(|d| d.id.clone())
            .collect();
        self.selection.clear();
        for unit in &view.units {
            if unit.owner == 0 && attackers.contains(&unit.kind) {
                self.selection.insert(unit.id);
            }
        }
        self.selected_resource = None;
        self.notice(&format!("Selected {} combat unit(s).", self.selection.len()), "info");
        self.refresh_ui();
    }

    fn set_speed(&mut self, speed: u64) {
        self.speed = speed.clamp(1, 8);
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &"setSpeed".into());
        let _ = Reflect::set(&message, &"speed".into(), &JsValue::from_f64(self.speed as f64));
        let _ = self.worker.post_message(&message);
        self.notice(&format!("Simulation speed: {}x.", self.speed), "info");
        self.refresh_ui();
    }

    fn set_running(&mut self, running: bool) {
        self.running = running;
        let message = Object::new();
        let _ = Reflect::set(&message, &"type".into(), &"setRunning".into());
        let _ = Reflect::set(&message, &"running".into(), &JsValue::from_bool(running));
        let _ = self.worker.post_message(&message);
    }

    fn toggle_pause(&mut self) {
        let next = !self.running;
        self.set_running(next);
        self.notice(if next { "Simulation resumed." } else { "Simulation paused." }, "info");
        self.refresh_ui();
    }

    fn new_game(&mut self) {
        if !self.window.confirm_with_message("Start a new battle? The current command queue is discarded.").unwrap_or(false) {
            return;
        }
        let seed = (Math::random() * 4_294_967_295.0) as u64 + 1;
        let args = Array::new();
        args.push(&JsValue::from_f64(seed as f64));
        self.post_action("newSession", args);
        self.set_running(true);
        self.selection.clear();
        self.selected_resource = None;
        self.mode = Mode::Normal;
        self.validation = None;
        self.last_upload_bytes = None;
        self.last_archive_bytes = None;
        self.notice("New battle started.", "info");
        self.refresh_ui();
    }

    fn on_import(&mut self) {
        let Some(input) = self
            .document
            .get_element_by_id("import")
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(files) = input.files() else { return };
        let Some(file) = files.get(0) else { return };
        input.set_value("");
        let worker = self.worker.clone();
        spawn_local(async move {
            match JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => {
                    let bytes = Uint8Array::new(&buffer).to_vec();
                    let message = Object::new();
                    let _ = Reflect::set(&message, &"type".into(), &"action".into());
                    let _ = Reflect::set(&message, &"method".into(), &"loadArchive".into());
                    let args = Array::new();
                    args.push(&Uint8Array::from(bytes.as_slice()).into());
                    let _ = Reflect::set(&message, &"args".into(), &args.into());
                    let _ = worker.post_message(&message);
                }
                Err(e) => {
                    let message = Object::new();
                    let _ = Reflect::set(&message, &"type".into(), &"error".into());
                    let _ = Reflect::set(
                        &message,
                        &"message".into(),
                        &JsValue::from_str(&format!("Could not read the archive: {e:?}")),
                    );
                    let _ = worker.post_message(&message);
                }
            }
        });
    }

    fn next_overlay(&self) -> Option<String> {
        let state = self.state.as_ref()?;
        state
            .get("overlays")?
            .as_array()?
            .iter()
            .find(|o| !o.get("active").and_then(|a| a.as_bool()).unwrap_or(false))
            .and_then(|o| o.get("id")?.as_str().map(|s| s.to_string()))
    }

    fn set_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "queue" => "queue",
            "replay" => "replay",
            _ => "battle",
        }
        .to_string();
        let battle = self.document.get_element_by_id("tab-battle");
        let queue = self.document.get_element_by_id("tab-queue");
        let replay = self.document.get_element_by_id("tab-replay");
        if let Some(b) = battle.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            b.set_hidden(self.tab != "battle");
        }
        if let Some(q) = queue.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            q.set_hidden(self.tab != "queue");
        }
        if let Some(r) = replay.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            r.set_hidden(self.tab != "replay");
        }
        if let Ok(buttons) = self.document.query_selector_all("[data-act='tab']") {
            for i in 0..buttons.length() {
                if let Some(el) = buttons.get(i).and_then(|e| e.dyn_into::<Element>().ok()) {
                    let selected = el.get_attribute("data-tab").as_deref() == Some(self.tab.as_str());
                    let _ = el.set_attribute("aria-selected", if selected { "true" } else { "false" });
                }
            }
        }
        self.refresh_ui();
    }

    // --- UI -------------------------------------------------------------------------------

    fn notice(&mut self, text: &str, tone: &str) {
        if self.last_notice == text {
            return;
        }
        self.last_notice = text.to_string();
        if let Some(el) = self.document.get_element_by_id("notice") {
            el.set_text_content(Some(text));
            let _ = el.set_attribute("class", &format!("notice {tone}"));
        }
    }

    fn refresh_ui(&mut self) {
        self.update_topbar();
        self.update_hud();
        self.update_log();
        if self.tab == "queue" {
            self.update_queue();
        }
        self.update_replay_ui();
        self.update_mode_hint();
        self.update_gameover();
    }

    fn update_topbar(&mut self) {
        let Some(state) = &self.state else { return };
        let Some(view) = &self.view else { return };
        set_text(&self.document, "stat-gold", &view.gold.to_string());
        set_text(&self.document, "stat-oil", &view.oil.to_string());
        set_text(
            &self.document,
            "stat-supply",
            &format!("{}/{}", view.supply_used, view.supply_cap),
        );
        let tick = j_u64(state, "tick");
        let wave_text = if let Some(next) = view.next_wave_tick {
            let secs = next.saturating_sub(tick) as f64 / TICKS_PER_SECOND;
            if secs <= 0.0 {
                "INCOMING".to_string()
            } else {
                format!("{:.0}s", secs)
            }
        } else {
            "—".to_string()
        };
        set_text(&self.document, "stat-wave", &wave_text);
        set_text(&self.document, "stat-clock", &j_str(state, "clock"));
        let player_ratio = view.player_hq_fraction();
        let enemy_ratio = view.enemy_hq_fraction();
        set_width(&self.document, "hq-player-bar", player_ratio);
        set_width(&self.document, "hq-enemy-bar", enemy_ratio);
        set_text(
            &self.document,
            "hq-player-hp",
            &format!("{}/{}", view.player_hq_hp, view.player_hq_max_hp),
        );
        set_text(
            &self.document,
            "hq-enemy-hp",
            &format!("{}/{}", view.enemy_hq_hp, view.enemy_hq_max_hp),
        );
        set_text(&self.document, "pause", if self.running { "⏸ Pause" } else { "▶ Resume" });
        if let Ok(buttons) = self.document.query_selector_all("[data-act='speed']") {
            for i in 0..buttons.length() {
                if let Some(el) = buttons.get(i).and_then(|e| e.dyn_into::<Element>().ok()) {
                    let on = el.get_attribute("data-speed").and_then(|s| s.parse::<u64>().ok()) == Some(self.speed);
                    let _ = el.set_class_name(if on { "on" } else { "" });
                }
            }
        }
    }

    fn update_hud(&mut self) {
        let Some(view) = &self.view else { return };

        let mut selection = String::new();
        if let Some(id) = self.selected_resource {
            if let Some(r) = view.resources.iter().find(|r| r.id == id) {
                let icon = if r.kind == "gold" { "🪙" } else { "🛢" };
                selection.push_str(&format!(
                    "<div class=\"selected-title\"><span class=\"icon\">{icon}</span><div><h3>{} Field</h3><small>{}</small></div></div>",
                    if r.kind == "gold" { "Gold" } else { "Oil" },
                    if r.has_derrick { "Derrick online" } else { "Unworked" }
                ));
                selection.push_str(&format!(
                    "<div class=\"kv\"><span>Remaining</span><b>{} / {}</b></div>",
                    r.amount, r.max_amount
                ));
                selection.push_str("<p class=\"hint\">Select workers and right-click the field to mine. Oil needs an Oil Derrick built on the field.</p>");
                if r.kind == "gold" {
                    selection.push_str("<button data-act=\"harvest\">⛏ Mine with selected workers</button>");
                }
            }
        } else if let Some(b) = self.selected_building() {
            let owner = if b.owner == 0 { "Your" } else { "Enemy" };
            selection.push_str(&format!(
                "<div class=\"selected-title\"><span class=\"icon\">{}</span><div><h3>{}</h3><small>{} {}</small></div></div>",
                esc(&b.icon),
                esc(&b.name),
                owner,
                if b.complete { "building" } else { "construction site" }
            ));
            selection.push_str(&format!(
                "<div class=\"hpbar{}\"><i style=\"width:{:.1}%\"></i></div>",
                if b.hp * 3 < b.max_hp { " low" } else { "" },
                if b.max_hp == 0 { 0.0 } else { b.hp as f64 / b.max_hp as f64 * 100.0 }
            ));
            selection.push_str(&format!(
                "<div class=\"kv\"><span>Armour</span><b>{} / {}</b></div>",
                b.hp, b.max_hp
            ));
            if !b.complete {
                selection.push_str(&format!(
                    "<div class=\"kv\"><span>Construction</span><b>{}%</b></div><div class=\"smallbar\"><i style=\"width:{}%\"></i></div>",
                    b.construction_progress, b.construction_progress
                ));
            } else {
                selection.push_str(&format!(
                    "<div class=\"kv\"><span>Rally point</span><b>{}, {}</b></div>",
                    b.rally_x, b.rally_y
                ));
                if b.owner == 0 {
                    selection.push_str("<p class=\"hint\">Right-click the ground to move the rally point.</p>");
                }
            }
            if !b.train.is_empty() {
                selection.push_str("<div class=\"panel-title\" style=\"margin-top:9px\">PRODUCTION</div>");
                for (i, slot) in b.train.iter().enumerate() {
                    selection.push_str(&format!(
                        "<div class=\"queue-item\"><span>{}</span><span class=\"grow\">{}<div class=\"smallbar\"><i style=\"width:{}%\"></i></div></span><span class=\"pct\">{}%</span>{}</div>",
                        esc(&slot.icon),
                        esc(&slot.name),
                        slot.progress_percent,
                        slot.progress_percent,
                        if b.owner == 0 {
                            format!("<button data-act=\"cancel\" data-building=\"{}\" data-slot=\"{}\">✕</button>", b.id, i)
                        } else { String::new() }
                    ));
                }
            }
        } else {
            let units: Vec<&UnitView> = view.units.iter().filter(|u| self.selection.contains(&u.id)).collect();
            if units.is_empty() {
                selection.push_str("<p class=\"muted\">Nothing selected. Drag a box around units, or click a unit or building.</p><p class=\"hint\">Right-click orders: enemy = attack, gold = mine, ground = move. A then left-click = attack-move.</p>");
            } else {
                let mut by_kind: std::collections::BTreeMap<&str, u32> = std::collections::BTreeMap::new();
                for u in &units {
                    *by_kind.entry(u.kind.as_str()).or_default() += 1;
                }
                let title = if units.len() == 1 {
                    format!("{} {}", esc(&units[0].icon), esc(&units[0].name))
                } else {
                    format!("{} units selected", units.len())
                };
                let owner = if units[0].owner == 0 { "Your" } else { "Enemy" };
                selection.push_str(&format!(
                    "<div class=\"selected-title\"><span class=\"icon\">{}</span><div><h3>{title}</h3><small>{owner} force</small></div></div>",
                    if units[0].owner == 0 { "🎖" } else { "☠" }
                ));
                if units.len() == 1 {
                    let u = units[0];
                    selection.push_str(&format!(
                        "<div class=\"hpbar{}\"><i style=\"width:{:.1}%\"></i></div>",
                        if u.hp * 3 < u.max_hp { " low" } else { "" },
                        if u.max_hp == 0 { 0.0 } else { u.hp as f64 / u.max_hp as f64 * 100.0 }
                    ));
                    selection.push_str(&format!(
                        "<div class=\"kv\"><span>HP</span><b>{} / {}</b></div><div class=\"kv\"><span>State</span><b>{}</b></div><div class=\"kv\"><span>Activity</span><b>{}</b></div>",
                        u.hp, u.max_hp, esc(&u.state), esc(&u.activity)
                    ));
                    if u.carrying > 0 {
                        selection.push_str(&format!(
                            "<div class=\"kv\"><span>Cargo</span><b>{} {}</b></div>",
                            u.carrying, esc(&u.carrying_kind)
                        ));
                    }
                } else {
                    let total_hp: u32 = units.iter().map(|u| u.hp).sum();
                    let total_max: u32 = units.iter().map(|u| u.max_hp).sum();
                    selection.push_str(&format!(
                        "<div class=\"kv\"><span>Total armour</span><b>{} / {}</b></div>",
                        total_hp, total_max
                    ));
                    selection.push_str(&format!(
                        "<div class=\"kv\"><span>Composition</span><b>{}</b></div>",
                        by_kind
                            .iter()
                            .map(|(k, n)| format!("{k} ×{n}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        }
        update_html(&self.document, "selection", &mut self.last_selection, selection);

        let mut command = String::from("<div class=\"panel-title\">COMMANDS</div><div class=\"grid-buttons\">");
        command.push_str("<button data-act=\"attack-move\">⚔ Attack-move <kbd>A</kbd></button>");
        command.push_str("<button data-act=\"stop\">✋ Stop <kbd>S</kbd></button>");
        command.push_str("<button data-act=\"harvest\">⛏ Harvest <kbd>H</kbd></button>");
        command.push_str("<button data-act=\"select-army\">🎖 Select army</button>");
        command.push_str("</div>");
        if let Some(b) = self.selected_building() {
            if b.owner == 0 {
                command.push_str(&format!("<p class=\"hint\">Selected building #{}. Right-click the ground to set its rally point.</p>", b.id));
            }
        }
        update_html(&self.document, "command-panel", &mut self.last_command, command);

        let workers = self.selected_units().iter().filter(|u| u.kind == "worker").count();
        let build_panel = self.document.get_element_by_id("build-panel");
        if let Some(panel) = build_panel.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            let hidden = workers == 0;
            if panel.hidden() != hidden {
                panel.set_hidden(hidden);
            }
        }
        if workers > 0 {
            let mut html = String::from("<div class=\"panel-title\">CONSTRUCTION</div>");
            let gold = view.gold;
            let oil = view.oil;
            for def in view.building_types.iter().filter(|d| d.buildable) {
                let disabled = gold < def.cost_gold || oil < def.cost_oil;
                let selected = matches!(&self.mode, Mode::Build(id) if id == &def.id);
                html.push_str(&format!(
                    "<button class=\"card-button{}\" data-act=\"build\" data-building=\"{}\"{}><span class=\"name\">{} {}</span><span class=\"meta\">{} · {} ticks</span><span class=\"cost\">{}g{}o</span></button>",
                    if selected { " on" } else { "" },
                    esc(&def.id),
                    if disabled { " disabled" } else { "" },
                    esc(&def.icon),
                    esc(&def.name),
                    esc(&def.description),
                    def.build_ticks,
                    def.cost_gold,
                    if def.cost_oil > 0 { format!(" · {} oil", def.cost_oil) } else { String::new() }
                ));
            }
            html.push_str("<p class=\"hint\">Click a building, then left-click its footprint on the map.</p>");
            update_html(&self.document, "build-panel", &mut self.last_build, html);
        }

        let train_panel = self.document.get_element_by_id("train-panel");
        let selected_building = self.selected_building().cloned();
        if let Some(panel) = train_panel.and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            let hidden = selected_building.is_none();
            if panel.hidden() != hidden {
                panel.set_hidden(hidden);
            }
        }
        if let Some(b) = selected_building {
            let mut html = String::from("<div class=\"panel-title\">PRODUCTION</div>");
            if b.owner == 0 && b.complete {
                if let Some(def) = view.building_types.iter().find(|d| d.id == b.kind) {
                    if def.produces.is_empty() {
                        html.push_str("<p class=\"hint\">This building does not train units.</p>");
                    }
                    for unit_id in &def.produces {
                        if let Some(unit) = view.unit_types.iter().find(|u| &u.id == unit_id) {
                            let can_afford = view.gold >= unit.cost_gold
                                && view.oil >= unit.cost_oil
                                && view.supply_used.saturating_add(unit.supply) <= view.supply_cap;
                            html.push_str(&format!(
                                "<button class=\"card-button\" data-act=\"train\" data-building=\"{}\" data-unit=\"{}\" data-count=\"1\"{}><span class=\"name\">{} {}</span><span class=\"meta\">{} · {} ticks · {} supply</span><span class=\"cost\">{}g{}{}</span></button>",
                                b.id,
                                esc(&unit.id),
                                if can_afford { "" } else { " disabled" },
                                esc(&unit.icon),
                                esc(&unit.name),
                                esc(&unit.description),
                                unit.train_ticks,
                                unit.supply,
                                unit.cost_gold,
                                if unit.cost_oil > 0 { format!(" · {} oil", unit.cost_oil) } else { String::new() },
                                if can_afford { "" } else { " (insufficient)" }
                            ));
                        }
                    }
                }
                html.push_str("<p class=\"hint\">Units deploy toward the rally point.</p>");
            } else {
                html.push_str("<p class=\"hint\">Only completed friendly buildings can train.</p>");
            }
            update_html(&self.document, "train-panel", &mut self.last_train, html);
        }
    }

    fn update_log(&mut self) {
        let Some(state) = &self.state else { return };
        let entries: Vec<String> = state
            .get("eventLog")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let signature = entries.join("\n");
        if signature == self.last_log {
            return;
        }
        self.last_log = signature;
        let mut html = String::new();
        for line in entries.iter().take(14) {
            let class = if line.contains("wave") || line.contains("Wave") || line.contains("destroyed") {
                "warn"
            } else if line.contains("fallen") || line.contains("defeat") {
                "bad"
            } else {
                ""
            };
            html.push_str(&format!("<li class=\"{class}\">{}</li>", esc(line)));
        }
        if html.is_empty() {
            html.push_str("<li class=\"muted\">No events yet.</li>");
        }
        set_html(&self.document, "game-log", &html);
    }

    fn update_queue(&mut self) {
        let Some(state) = self.state.as_ref() else { return };
        let Some(view) = &self.view else { return };
        let facts = [
            ("Tick", j_str(&state, "tick")),
            ("Clock", j_str(&state, "clock")),
            ("Phase", esc(&view.phase)),
            ("Sequencer", esc(&j_str(&state, "sequencerState"))),
            ("Commands recorded", j_str(&state, "commands")),
            ("Autonomous steps", j_str(&state, "autonomousSteps")),
            ("Next event tick", j_string_or(&state, "nextEventTick", "none")),
            ("Logic digest", esc(&j_str(&state, "logicDigest"))),
            ("State digest", esc(&j_str(&state, "stateDigest"))),
            ("Transcript", esc(&j_str(&state, "transcript"))),
            ("Last snapshot", esc(&j_string_or(&state, "lastSnapshot", "—"))),
            ("Static data", esc(&j_str_array(&state, "namespaces"))),
            ("Component", esc(&component_label(&state))),
        ];
        let mut facts_html = String::new();
        for (k, v) in facts {
            facts_html.push_str(&format!("<dt>{k}</dt><dd>{v}</dd>"));
        }
        set_html(&self.document, "facts", &facts_html);

        let validation_metrics = self.validation.as_ref();
        let metrics = [
            ("Command envelopes", j_u64(state, "commands").to_string()),
            ("Tick span", j_u64(state, "tick").to_string()),
            ("Next event tick", j_string_or(state, "nextEventTick", "none")),
            ("Last portable archive", format_size(self.last_archive_bytes)),
            ("Last server upload", format_size(self.last_upload_bytes)),
            (
                "Last replay",
                validation_metrics
                    .and_then(|v| v.get("replayMs").and_then(|n| n.as_f64()))
                    .map(|ms| format!("{ms:.1} ms"))
                    .unwrap_or_else(|| "not run".to_string()),
            ),
            (
                "Replayed commands",
                validation_metrics
                    .and_then(|v| v.get("commandsReplayed").and_then(|n| n.as_u64()))
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string()),
            ),
            (
                "Replay event steps",
                validation_metrics
                    .and_then(|v| v.get("serverEventSteps").and_then(|n| n.as_u64()))
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string()),
            ),
            (
                "Replay autonomous events",
                validation_metrics
                    .and_then(|v| v.get("autonomousEvents").and_then(|n| n.as_u64()))
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_string()),
            ),
            ("Autosave", "IndexedDB · sessions/autosave".to_string()),
        ];
        let mut metrics_html = String::new();
        for (k, v) in metrics {
            metrics_html.push_str(&format!("<dt>{k}</dt><dd>{v}</dd>"));
        }
        set_html(&self.document, "transfer-metrics", &metrics_html);

        let mut overlays = String::new();
        if let Some(list) = state.get("overlays").and_then(|v| v.as_array()) {
            for o in list {
                let active = o.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
                let id = o.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let title = o.get("title").and_then(|v| v.as_str()).unwrap_or(id);
                let icon = o.get("icon").and_then(|v| v.as_str()).unwrap_or("");
                overlays.push_str(&format!(
                    "<div class=\"overlay-row{}\"><span>{}</span><span class=\"grow\">{}<small>{}</small></span><button data-act=\"overlay\" data-overlay=\"{}\"{}>{}</button></div>",
                    if active { " active" } else { "" },
                    esc(icon),
                    esc(title),
                    esc(id),
                    esc(id),
                    if active { " disabled" } else { "" },
                    if active { "Active" } else { "Apply" }
                ));
            }
        }
        set_html(&self.document, "overlays", &overlays);

        if let Some(v) = &self.validation {
            let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
            let message = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
            let mut html = String::new();
            if !ok {
                html.push_str(
                    "<div class=\"divergence\">⚠ STATE OR TRANSCRIPT DIVERGENCE — do not trust this session</div>",
                );
            }
            html.push_str(&format!("<b>{}</b>", esc(message)));
            if let (Some(cs), Some(ss), Some(ct), Some(st)) = (
                v.get("clientState").and_then(|x| x.as_str()),
                v.get("serverState").and_then(|x| x.as_str()),
                v.get("clientTranscript").and_then(|x| x.as_str()),
                v.get("serverTranscript").and_then(|x| x.as_str()),
            ) {
                html.push_str(&format!(
                    "<br><span class=\"mono\">client state {}<br>server state {}<br>client transcript {}<br>server transcript {}</span>",
                    esc(cs),
                    esc(ss),
                    esc(ct),
                    esc(st)
                ));
            }
            set_validation(&self.document, &html, ok);
        } else {
            set_validation(&self.document, "", true);
        }

        let mut rows = String::new();
        if let Some(list) = state.get("activity").and_then(|v| v.as_array()) {
            for a in list {
                rows.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td class=\"mono\">{}</td><td class=\"status-{}\">{}</td><td class=\"detail\">{}</td><td>{}</td><td>{}</td></tr>",
                    a.get("sequence").and_then(|v| v.as_u64()).unwrap_or(0),
                    a.get("tick").and_then(|v| v.as_u64()).unwrap_or(0),
                    esc(a.get("command").and_then(|v| v.as_str()).unwrap_or("")),
                    esc(a.get("status").and_then(|v| v.as_str()).unwrap_or("")),
                    esc(a.get("status").and_then(|v| v.as_str()).unwrap_or("")),
                    esc(a.get("detail").and_then(|v| v.as_str()).unwrap_or("")),
                    a.get("steppedEvents").and_then(|v| v.as_u64()).unwrap_or(0),
                    a.get("nextEventTick").and_then(|v| v.as_u64()).map(|t| t.to_string()).unwrap_or_else(|| "—".to_string()),
                ));
            }
        }
        set_html(&self.document, "activity", &rows);
    }

    fn update_mode_hint(&mut self) {
        let text = match &self.mode {
            Mode::Normal => None,
            Mode::AttackMove => Some("ATTACK-MOVE · left-click destination · right-click / Esc cancels".to_string()),
            Mode::Build(id) => self
                .view
                .as_ref()
                .and_then(|v| v.building_types.iter().find(|d| &d.id == id))
                .map(|d| format!("PLACE {} · left-click footprint · right-click / Esc cancels", d.name.to_uppercase())),
        };
        if let Some(el) = self.document.get_element_by_id("mode-hint").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            match text {
                Some(text) => {
                    el.set_text_content(Some(&text));
                    el.set_hidden(false);
                }
                None => el.set_hidden(true),
            }
        }
    }

    fn update_gameover(&mut self) {
        let Some(view) = &self.view else { return };
        let over = view.phase != "playing";
        let victory = view.phase == "victory";
        if over && self.running {
            self.set_running(false);
            self.notice("Battle over. The simulation is paused; start a new battle when ready.", "info");
        }
        if let Some(el) = self.document.get_element_by_id("gameover").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
            el.set_hidden(!over);
        }
        if over {
            set_text(&self.document, "gameover-title", if victory { "SECTOR SECURED" } else { "HQ LOST" });
            let text = if victory {
                "The enemy headquarters is rubble. BosWars command is yours."
            } else {
                "Your headquarters has fallen. The enemy holds the sector."
            };
            set_text(&self.document, "gameover-text", text);
            if let Some(card) = self.document.query_selector(".gameover-card").ok().flatten() {
                let _ = card.set_attribute("class", if victory { "gameover-card" } else { "gameover-card danger" });
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Hit {
    Unit(u32),
    Building(u32),
    Resource(u32),
    Ground,
}

fn j_u64(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(|v| v.as_u64()).unwrap_or(0)
}

fn j_str(value: &Value, key: &str) -> String {
    value.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn j_string_or(value: &Value, key: &str, default: &str) -> String {
    value
        .get(key)
        .map(|v| {
            if let Some(s) = v.as_str() {
                s.to_string()
            } else if let Some(n) = v.as_u64() {
                n.to_string()
            } else {
                default.to_string()
            }
        })
        .unwrap_or_else(|| default.to_string())
}

fn j_str_array(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn component_label(value: &Value) -> String {
    value
        .get("component")
        .and_then(|c| {
            let game = c.get("gameId")?.as_str()?;
            let version = c.get("logicVersion")?.as_str()?;
            Some(format!("{game} v{version}"))
        })
        .unwrap_or_else(|| "—".to_string())
}

fn get_string(value: &JsValue, key: &str) -> String {
    Reflect::get(value, &key.into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

fn get_bool(value: &JsValue, key: &str) -> bool {
    Reflect::get(value, &key.into())
        .ok()
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn get_bytes(value: &JsValue, key: &str) -> Option<Vec<u8>> {
    let v = Reflect::get(value, &key.into()).ok()?;
    if v.is_undefined() || v.is_null() {
        return None;
    }
    Some(Uint8Array::new(&v).to_vec())
}

fn get_strings(value: &JsValue, key: &str) -> Vec<String> {
    let Ok(array) = Reflect::get(value, &key.into()) else { return Vec::new() };
    let Ok(array) = array.dyn_into::<Array>() else { return Vec::new() };
    array.iter().filter_map(|v| v.as_string()).collect()
}

fn format_clock_ticks(ticks: u64) -> String {
    let seconds = ticks / 10;
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    let s = seconds % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn format_size(bytes: Option<usize>) -> String {
    match bytes {
        None => "—".to_string(),
        Some(n) if n < 1024 => format!("{n} B"),
        Some(n) if n < 1024 * 1024 => format!("{:.1} KiB", n as f64 / 1024.0),
        Some(n) => format!("{:.2} MiB", n as f64 / (1024.0 * 1024.0)),
    }
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn set_text(document: &Document, id: &str, text: &str) {
    if let Some(el) = document.get_element_by_id(id) {
        el.set_text_content(Some(text));
    }
}

fn set_width(document: &Document, id: &str, ratio: f64) {
    if let Some(el) = document.get_element_by_id(id) {
        let _ = el.set_attribute(
            "style",
            &format!("width:{:.1}%", (ratio * 100.0).clamp(0.0, 100.0)),
        );
    }
}

fn update_html(document: &Document, id: &str, cache: &mut String, html: String) {
    if *cache != html {
        set_html(document, id, &html);
        *cache = html;
    }
}

fn set_html(document: &Document, id: &str, html: &str) {
    if let Some(el) = document.get_element_by_id(id) {
        if el.inner_html() != html {
            el.set_inner_html(html);
        }
    }
}

fn set_validation(document: &Document, html: &str, good: bool) {
    if let Some(el) = document.get_element_by_id("validation").and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
        el.set_hidden(html.is_empty());
        el.set_inner_html(html);
        let _ = el.set_class_name(if good { "validation" } else { "validation bad" });
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    if let Err(e) = App::new() {
        web_sys::console::error_1(&e);
    }
}

pub fn download_bytes(bytes: &[u8], name: &str) {
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let options = BlobPropertyBag::new();
    options.set_type("application/octet-stream");
    let Ok(blob) = Blob::new_with_u8_array_sequence_and_options(&parts.into(), &options) else {
        return;
    };
    let Ok(url) = Url::create_object_url_with_blob(&blob) else {
        return;
    };
    if let Some(window) = web_sys::window() {
        if let Some(document) = window.document() {
            if let Ok(element) = document.create_element("a") {
                if let Ok(anchor) = element.dyn_into::<HtmlAnchorElement>() {
                    anchor.set_href(&url);
                    anchor.set_download(name);
                    anchor.click();
                }
            }
        }
    }
    Url::revoke_object_url(&url).ok();
}
