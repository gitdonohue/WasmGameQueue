// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! BosWars browser front-end. The canvas, HUD, input handling and worker protocol are Rust.

mod app;
mod idb;
mod render;

pub use app::start;
