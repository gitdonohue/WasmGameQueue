use wasm_game_queue_runtime::protocol::{StructuredValue, decode_struct};

#[derive(Clone, Debug, PartialEq)]
pub struct PlotView {
    pub index: u32,
    pub is_empty: bool,
    pub is_ready: bool,
    pub crop_id: Option<String>,
    pub icon: String,
    pub planted_at: u64,
    pub ready_at: u64,
    pub grow_time: u64,
}

impl PlotView {
    /// Idle-frame display projection (zero WASM calls between scheduled events).
    pub fn is_ready_at(&self, display_tick: u64) -> bool {
        !self.is_empty && (self.is_ready || display_tick >= self.ready_at)
    }

    pub fn remaining_at(&self, display_tick: u64) -> u64 {
        if self.is_empty || display_tick >= self.ready_at {
            0
        } else {
            self.ready_at - display_tick
        }
    }

    pub fn progress_at(&self, display_tick: u64) -> f64 {
        if self.is_empty {
            return 0.0;
        }
        if self.grow_time == 0 || display_tick >= self.ready_at {
            return 1.0;
        }
        if display_tick <= self.planted_at {
            return 0.0;
        }
        ((display_tick - self.planted_at) as f64 / self.grow_time as f64).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeedStackView {
    pub id: String,
    pub icon: String,
    pub amount: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CropStackView {
    pub id: String,
    pub icon: String,
    pub amount: u32,
    pub unit_sell_price: u32,
    pub total_sell_value: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MarketListingView {
    pub id: String,
    pub icon: String,
    pub base_buy_price: u32,
    pub base_sell_price: u32,
    pub buy_price: u32,
    pub sell_price: u32,
    pub grow_time: u64,
    pub modifier: f64,
    pub profit_per_seed: i32,
    pub trend_percent: i32,
    pub is_modified: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FarmView {
    pub tick: u64,
    pub coins: u32,
    pub total_plots: u32,
    pub ready_to_harvest: u32,
    pub growing_crops: u32,
    pub total_seeds: u32,
    pub total_crops: u32,
    pub total_barn_value: u32,
    pub next_plot_price: u32,
    pub plot_price_growth: f64,
    pub can_buy_plot: bool,
    pub manual_rotate_cost: u32,
    pub can_rotate_market: bool,
    pub crop_catalog_size: u32,
    pub market_trend: f64,
    pub market_trend_percent: i32,
    pub market_rotation_ticks: u64,
    pub next_market_rotation_tick: u64,
    pub action_message: String,
    pub plots: Vec<PlotView>,
    pub seeds: Vec<SeedStackView>,
    pub crops: Vec<CropStackView>,
    pub market_listings: Vec<MarketListingView>,
}

impl FarmView {
    pub fn market_rotation_remaining_at(&self, display_tick: u64) -> u64 {
        self.next_market_rotation_tick.saturating_sub(display_tick)
    }

    /// Decodes the canonical farm-view arena returned by the Rust `termfarm` WASM component.
    /// All game math and derived values are computed inside the component.
    pub fn decode(value: &StructuredValue) -> Self {
        if value.is_empty() {
            return Self::default();
        }

        let seq = |key: &str| -> Vec<u32> {
            value
                .get_field(0, key)
                .and_then(|i| value.seq_at(i))
                .map(|s| s.to_vec())
                .unwrap_or_default()
        };
        let string = |idx: u32, key: &str| value.get_str(idx, key).unwrap_or_default().to_string();

        let plots = seq("plots")
            .into_iter()
            .map(|n| {
                let is_empty = value.get_bool(n, "is_empty");
                if is_empty {
                    PlotView {
                        index: value.get_u32(n, "index"),
                        is_empty: true,
                        is_ready: false,
                        crop_id: None,
                        icon: String::new(),
                        planted_at: 0,
                        ready_at: 0,
                        grow_time: 0,
                    }
                } else {
                    PlotView {
                        index: value.get_u32(n, "index"),
                        is_empty: false,
                        is_ready: value.get_bool(n, "is_ready"),
                        crop_id: value.get_str(n, "crop_id").map(str::to_string),
                        icon: string(n, "icon"),
                        planted_at: value.get_u64(n, "planted_at"),
                        ready_at: value.get_u64(n, "ready_at"),
                        grow_time: value.get_u64(n, "grow_time"),
                    }
                }
            })
            .collect();

        let seeds = seq("seeds")
            .into_iter()
            .map(|n| decode_struct!(value, n, SeedStackView { id: str, icon: str, amount: u32 }))
            .collect();

        let crops = seq("crops")
            .into_iter()
            .map(|n| {
                decode_struct!(value, n, CropStackView {
                    id: str,
                    icon: str,
                    amount: u32,
                    unit_sell_price: u32,
                    total_sell_value: u32,
                })
            })
            .collect();

        let market_listings = seq("market_listings")
            .into_iter()
            .map(|n| {
                decode_struct!(value, n, MarketListingView {
                    id: str,
                    icon: str,
                    base_buy_price: u32,
                    base_sell_price: u32,
                    buy_price: u32,
                    sell_price: u32,
                    grow_time: u64,
                    modifier: f64,
                    profit_per_seed: s32,
                    trend_percent: s32,
                    is_modified: bool,
                })
            })
            .collect();

        decode_struct!(value, 0, Self {
            tick: u64,
            coins: u32,
            total_plots: u32,
            ready_to_harvest: u32,
            growing_crops: u32,
            total_seeds: u32,
            total_crops: u32,
            total_barn_value: u32,
            next_plot_price: u32,
            plot_price_growth: f64,
            can_buy_plot: bool,
            manual_rotate_cost: u32,
            can_rotate_market: bool,
            crop_catalog_size: u32,
            market_trend: f64,
            market_trend_percent: s32,
            market_rotation_ticks: u64,
            next_market_rotation_tick: u64,
            action_message: str,
        }; plots, seeds, crops, market_listings)
    }
}

pub fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m {secs:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {secs:02}s")
    } else {
        format!("{secs}s")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueueActivityEntry {
    pub sequence: u64,
    pub tick: u64,
    pub command_summary: String,
    pub status: wasm_game_queue_runtime::protocol::OutcomeStatus,
    pub detail: String,
    pub stepped_events: usize,
    pub next_event_tick: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ServerValidationReport {
    pub is_valid: bool,
    pub commands_replayed: usize,
    pub elapsed_logical_ticks: u64,
    pub server_event_steps: usize,
    pub client_state_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub server_state_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub client_transcript_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub server_transcript_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub replay_duration: std::time::Duration,
    pub summary: String,
}
