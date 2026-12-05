//! Client-side helpers over the farm view types generated from `model/termfarm2.wit`
//! (see `model.generated.rs`). All game math and derived values are computed in the guest.

use crate::model::{FarmView, PlotView};

impl PlotView {
    /// Idle-frame display projection (zero WASM calls between scheduled events).
    pub fn is_ready_at(&self, display_tick: u64) -> bool {
        !self.is_empty && (self.is_ready || display_tick >= self.ready_at.unwrap_or_default())
    }

    pub fn remaining_at(&self, display_tick: u64) -> u64 {
        let ready_at = self.ready_at.unwrap_or_default();
        if self.is_empty || display_tick >= ready_at {
            0
        } else {
            ready_at - display_tick
        }
    }

    pub fn progress_at(&self, display_tick: u64) -> f64 {
        if self.is_empty {
            return 0.0;
        }
        let planted_at = self.planted_at.unwrap_or_default();
        let grow_time = self.grow_time.unwrap_or_default();
        if grow_time == 0 || display_tick >= self.ready_at.unwrap_or_default() {
            return 1.0;
        }
        if display_tick <= planted_at {
            return 0.0;
        }
        ((display_tick - planted_at) as f64 / grow_time as f64).clamp(0.0, 1.0)
    }
}

impl FarmView {
    pub fn market_rotation_remaining_at(&self, display_tick: u64) -> u64 {
        self.next_market_rotation_tick.saturating_sub(display_tick)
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
