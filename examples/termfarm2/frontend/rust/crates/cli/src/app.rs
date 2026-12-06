use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use termfarm2_client::{
    format_duration, QueueActivityEntry, ServerValidationReport, SessionController,
};
use termfarm2_client::runtime::protocol::Sha256Digest;

use crate::options::CliOptions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Farm,
    Inventory,
    Market,
    Queue,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Farm, Tab::Inventory, Tab::Market, Tab::Queue];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }

    pub fn from_index(i: usize) -> Self {
        Self::ALL[i % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeSeverity {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub title: String,
    pub message: String,
    pub severity: NoticeSeverity,
}

impl Notice {
    pub fn new(title: impl Into<String>, message: impl Into<String>, severity: NoticeSeverity) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            severity,
        }
    }
}

#[derive(Clone, Debug)]
pub struct OverlayStatus {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub is_active: bool,
}

/// Reactive state container for the TUI. Contains zero game balance data or simulation math;
/// every rule executes in the C# WebAssembly component behind `SessionController`.
pub struct App {
    pub session: SessionController,
    pub options: CliOptions,
    pub active_tab: Tab,
    pub live_clock_running: bool,
    pub selected_seed_id: Option<String>,
    pub notice: Notice,
    pub last_validation: Option<ServerValidationReport>,
    pub should_quit: bool,
}

impl App {
    pub fn new(session: SessionController, options: CliOptions) -> Self {
        let live_clock_running = options.enable_live_clock;
        let mut app = Self {
            session,
            options,
            active_tab: Tab::Farm,
            live_clock_running,
            selected_seed_id: None,
            notice: Notice::new(
                "Starting",
                "Loading C# WASM game component and static data packs...",
                NoticeSeverity::Info,
            ),
            last_validation: None,
            should_quit: false,
        };
        app.initialize_session();
        app.ensure_valid_selected_seed();
        app
    }

    fn initialize_session(&mut self) {
        if !self.options.start_fresh {
            if let Some(path) = self.options.save_file_path.clone() {
                if path.is_file() {
                    let outcome = fs::read(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| self.session.load_portable_replay_archive(&bytes));
                    match outcome {
                        Ok(()) => {
                            self.notice = Notice::new(
                                "Session Restored",
                                format!(
                                    "Replayed saved command queue ({} commands).",
                                    self.session.recorded_commands().len()
                                ),
                                NoticeSeverity::Success,
                            );
                        }
                        Err(err) => {
                            self.session
                                .start_new_session(self.options.initial_seed, "termfarm2-offline-01");
                            self.save_archive_quietly();
                            self.notice = Notice::new(
                                "Started Fresh Session",
                                format!("Could not replay prior save ({err}); started a fresh farm."),
                                NoticeSeverity::Warning,
                            );
                        }
                    }
                    return;
                }
            }
        }

        self.session
            .start_new_session(self.options.initial_seed, "termfarm2-offline-01");
        self.notice = Notice::new(
            "Welcome to TermFarm2!",
            "Buy seeds [1/2/3], plant [P], harvest [H], sell [S], warp time [W/T], or verify queue [V].",
            NoticeSeverity::Info,
        );
    }

    pub fn recent_activity(&self) -> Vec<&QueueActivityEntry> {
        self.session.activity_log().iter().rev().take(12).collect()
    }

    pub fn overlays(&self) -> Vec<OverlayStatus> {
        self.session
            .catalog()
            .live_ops_overlays()
            .into_iter()
            .map(|o| OverlayStatus {
                is_active: self.session.is_overlay_active(&o.id),
                id: o.id,
                title: o.title,
                icon: o.icon,
            })
            .collect()
    }

    /// 1 Hz live tick. Idle seconds make zero WASM calls.
    pub fn on_live_tick(&mut self) {
        if !self.live_clock_running {
            return;
        }
        let notes = self.session.tick_real_time(1);
        if !notes.is_empty() {
            self.notice = Notice::new("Autonomous Event", notes.join("    "), NoticeSeverity::Info);
            self.save_archive_quietly();
        }
        self.ensure_valid_selected_seed();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit();
            return;
        }

        match key.code {
            KeyCode::Esc => self.quit(),
            KeyCode::Char(c) => match c {
                'q' | 'Q' => self.quit(),
                '1' => self.buy_market_slot(0, 1),
                '2' => self.buy_market_slot(1, 1),
                '3' => self.buy_market_slot(2, 1),
                '!' => self.buy_market_slot(0, 5),
                '@' => self.buy_market_slot(1, 5),
                '#' => self.buy_market_slot(2, 5),
                '[' => self.cycle_selected_seed(-1),
                ']' => self.cycle_selected_seed(1),
                'p' | 'P' => self.plant_selected_seed(),
                'h' | 'H' => {
                    let outcome = self.session.harvest(None);
                    self.apply_outcome(outcome);
                }
                's' | 'S' => {
                    let outcome = self.session.sell_crops(None, 0);
                    self.apply_outcome(outcome);
                }
                'n' | 'N' => {
                    let outcome = self.session.buy_plot();
                    self.apply_outcome(outcome);
                }
                'r' | 'R' => {
                    let outcome = self.session.rotate_market_now();
                    self.apply_outcome(outcome);
                }
                ' ' => self.toggle_live_clock(),
                'm' | 'M' => self.fast_forward(60),
                'w' | 'W' | '+' => self.fast_forward(300),
                't' | 'T' => {
                    let rotation = self.session.current_farm.market_rotation_ticks.max(1);
                    self.fast_forward(rotation);
                }
                'v' | 'V' => self.validate_on_server(),
                'o' | 'O' => self.apply_next_overlay(),
                'c' | 'C' => self.create_snapshot(),
                'x' | 'X' => self.new_session(),
                _ => {}
            },
            KeyCode::Tab => self.active_tab = Tab::from_index(self.active_tab.index() + 1),
            KeyCode::BackTab => self.active_tab = Tab::from_index(self.active_tab.index() + 3),
            KeyCode::F(1) => self.active_tab = Tab::Farm,
            KeyCode::F(2) => self.active_tab = Tab::Inventory,
            KeyCode::F(3) => self.active_tab = Tab::Market,
            KeyCode::F(4) => self.active_tab = Tab::Queue,
            KeyCode::Left => self.cycle_selected_seed(-1),
            KeyCode::Right => self.cycle_selected_seed(1),
            _ => {}
        }

        self.ensure_valid_selected_seed();
    }

    fn quit(&mut self) {
        self.save_archive_quietly();
        self.should_quit = true;
    }

    fn toggle_live_clock(&mut self) {
        self.live_clock_running = !self.live_clock_running;
        self.notice = if self.live_clock_running {
            Notice::new(
                "Live Clock Resumed",
                "Advancing 1 tick/sec (0 WASM calls on idle seconds).",
                NoticeSeverity::Info,
            )
        } else {
            Notice::new(
                "Live Clock Paused",
                "Use [W] +5m or [T] +Rotation to fast-forward.",
                NoticeSeverity::Info,
            )
        };
    }

    fn buy_market_slot(&mut self, slot: usize, amount: u32) {
        let Some(listing) = self.session.current_farm.market_listings.get(slot) else {
            self.notice = Notice::new(
                "Market Empty",
                format!("No seed in market slot #{}.", slot + 1),
                NoticeSeverity::Warning,
            );
            return;
        };
        let seed_id = listing.id.clone();
        let outcome = self.session.buy_seed(&seed_id, amount);
        if outcome.0 {
            self.selected_seed_id = Some(seed_id);
        }
        self.apply_outcome(outcome);
    }

    fn plant_selected_seed(&mut self) {
        self.ensure_valid_selected_seed();
        let Some(seed_id) = self.selected_seed_id.clone() else {
            self.notice = Notice::new(
                "No Seeds Owned",
                "Buy seeds from the Market [1/2/3] before planting.",
                NoticeSeverity::Warning,
            );
            return;
        };
        let outcome = self.session.plant_seed(&seed_id, None);
        self.apply_outcome(outcome);
    }

    fn cycle_selected_seed(&mut self, delta: i32) {
        let seeds = &self.session.current_farm.seeds;
        if seeds.is_empty() {
            self.selected_seed_id = None;
            return;
        }
        let current = seeds
            .iter()
            .position(|s| Some(&s.id) == self.selected_seed_id.as_ref());
        let next = match current {
            None => 0,
            Some(i) => (i as i32 + delta).rem_euclid(seeds.len() as i32) as usize,
        };
        let seed = &seeds[next];
        self.notice = Notice::new(
            "Selected Seed",
            format!("{} {} ({}x owned)", seed.icon, seed.id, seed.amount),
            NoticeSeverity::Info,
        );
        self.selected_seed_id = Some(seed.id.clone());
    }

    fn fast_forward(&mut self, seconds: u64) {
        let (receipt, notes) = self.session.fast_forward(seconds);
        let steps = receipt.scheduled_steps.len();
        let message = if notes.is_empty() {
            format!("Skipped {seconds} idle ticks in {steps} WASM step(s).")
        } else {
            format!(
                "{} ({steps} WASM step(s) for {seconds} ticks)",
                notes.join("    ")
            )
        };
        self.notice = Notice::new(
            format!("Fast-Forwarded +{}", format_duration(seconds)),
            message,
            NoticeSeverity::Info,
        );
        self.save_archive_quietly();
    }

    fn validate_on_server(&mut self) {
        match self.session.validate_session_on_authoritative_server() {
            Ok(report) => {
                self.notice = Notice::new(
                    if report.is_valid {
                        "Server Validation Passed"
                    } else {
                        "Server Validation Failed"
                    },
                    report.summary.clone(),
                    if report.is_valid {
                        NoticeSeverity::Success
                    } else {
                        NoticeSeverity::Error
                    },
                );
                self.last_validation = Some(report);
            }
            Err(err) => {
                self.notice = Notice::new("Server Validation Failed", err, NoticeSeverity::Error);
            }
        }
    }

    fn apply_next_overlay(&mut self) {
        let next = self
            .overlays()
            .into_iter()
            .find(|o| !o.is_active);
        match next {
            None => {
                self.notice = Notice::new(
                    "Live-Ops Overlays",
                    "All catalog live-ops overlays are already active.",
                    NoticeSeverity::Info,
                );
            }
            Some(overlay) => {
                let outcome = self.session.apply_live_ops_overlay(&overlay.id);
                self.apply_outcome(outcome);
            }
        }
    }

    fn create_snapshot(&mut self) {
        match self.session.create_checkpoint_snapshot() {
            Ok(digest) => {
                self.save_archive_quietly();
                self.notice = Notice::new(
                    "Snapshot Created",
                    format!("WGQS state snapshot {}… committed to queue.", short_hex(digest, 16)),
                    NoticeSeverity::Success,
                );
            }
            Err(err) => {
                self.notice = Notice::new("Snapshot Failed", err, NoticeSeverity::Error);
            }
        }
    }

    fn new_session(&mut self) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        self.session.start_new_session(nanos.max(1), "termfarm2-offline-01");
        self.last_validation = None;
        self.save_archive_quietly();
        let farm = &self.session.current_farm;
        self.notice = Notice::new(
            "New Farm Initialized",
            format!(
                "Bootstrapped fresh session with {} coins and {} plots.",
                farm.coins, farm.total_plots
            ),
            NoticeSeverity::Info,
        );
    }

    fn apply_outcome(&mut self, (success, message): (bool, String)) {
        self.notice = Notice::new(
            if success {
                "Action Applied"
            } else {
                "Rule Rejected (State Unchanged)"
            },
            message,
            if success {
                NoticeSeverity::Success
            } else {
                NoticeSeverity::Warning
            },
        );
        self.save_archive_quietly();
    }

    fn ensure_valid_selected_seed(&mut self) {
        let seeds = &self.session.current_farm.seeds;
        let valid = self
            .selected_seed_id
            .as_ref()
            .is_some_and(|id| seeds.iter().any(|s| &s.id == id));
        if !valid {
            self.selected_seed_id = seeds.first().map(|s| s.id.clone());
        }
    }

    pub fn save_archive_quietly(&self) {
        let Some(path) = &self.options.save_file_path else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(path, self.session.export_portable_replay_archive());
    }
}

pub fn short_hex(digest: Sha256Digest, len: usize) -> String {
    digest.to_hex()[..len].to_string()
}

