// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Typed BosWars game data generated from `model/boswars.wit`.
//!
//! The guest has its own generated copy in `gamelogic/logic/src/model.generated.rs`; both are
//! produced by `model/generate.ps1` and use the same positional binary encoding.

#[path = "model.generated.rs"]
pub mod model;

pub use model::*;

impl GameView {
    pub fn is_over(&self) -> bool {
        self.phase != "playing"
    }

    pub fn wave_in_ticks(&self) -> Option<u64> {
        self.next_wave_tick.map(|t| t.saturating_sub(self.tick))
    }

    pub fn player_hq_fraction(&self) -> f64 {
        if self.player_hq_max_hp == 0 {
            0.0
        } else {
            (self.player_hq_hp as f64 / self.player_hq_max_hp as f64).clamp(0.0, 1.0)
        }
    }

    pub fn enemy_hq_fraction(&self) -> f64 {
        if self.enemy_hq_max_hp == 0 {
            0.0
        } else {
            (self.enemy_hq_hp as f64 / self.enemy_hq_max_hp as f64).clamp(0.0, 1.0)
        }
    }
}
