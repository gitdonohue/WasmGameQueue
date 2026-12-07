// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

//! Headless validation and deterministic bot tooling for BosWars Web.

pub mod bot;
pub mod validation;

pub use bot::{
    BotRun, MatrixOptions, MatrixReport, Scenario, SoakOptions, SoakReport, run_matrix, run_soak,
};
pub use validation::{validate_upload, ValidationOptions, ValidationReport};
