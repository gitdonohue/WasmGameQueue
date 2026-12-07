// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Client-side helpers over the generated view types.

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
    pub upload_bytes: usize,
    pub commands_replayed: usize,
    pub elapsed_logical_ticks: u64,
    pub server_event_steps: usize,
    pub autonomous_events: usize,
    pub client_state_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub server_state_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub client_transcript_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub server_transcript_digest: wasm_game_queue_runtime::protocol::Sha256Digest,
    pub replay_duration: std::time::Duration,
    pub summary: String,
}

pub fn format_clock(ticks: u64) -> String {
    // The simulation runs at 10 ticks per second.
    let secs = ticks / 10;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}
