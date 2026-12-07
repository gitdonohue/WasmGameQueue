// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Thin, game-data-free BosWars session controller. Game rules and balance live only in the
//! WebAssembly component; this crate records commands, runs the WasmGameQueue sequencer and
//! decodes the typed view.

pub mod controller;
pub mod models;
pub mod replay;

pub use controller::*;
pub use models::*;
pub use replay::*;
pub use wasm_game_queue_runtime as runtime;
