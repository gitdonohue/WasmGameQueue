//! Shared helpers for Rust WasmGameQueue guest components.
//!
//! The `wasm-game-queue:core/types` bindings are generated here once. A guest crate reuses them
//! so its own `Guest` implementation and these helpers share the same types:
//!
//! ```ignore
//! wit_bindgen::generate!({
//!     path: "<repo>/wit",
//!     world: "game-component",
//!     with: { "wasm-game-queue:core/types@0.1.0": wasm_game_queue_guest::types },
//! });
//! ```

mod bindings {
    wit_bindgen::generate!({
        path: "../../../../wit",
        world: "game-component",
    });
}

mod rng;
mod state_hash;
mod value_tree;

pub use bindings::wasm_game_queue::core::types;
pub use rng::DeterministicRng;
pub use state_hash::hash_state;
pub use value_tree::{ArenaView, VTree, empty_value};

use types::DomainRejection;

pub const CANONICAL_NAN_F64_BITS: u64 = 0x7ff8_0000_0000_0000;

/// Replaces every NaN with the canonical quiet NaN so hashes and snapshots stay deterministic.
pub fn canonicalize_f64(v: f64) -> f64 {
    if v.is_nan() {
        f64::from_bits(CANONICAL_NAN_F64_BITS)
    } else {
        v
    }
}

/// Builds a `DomainRejection` with empty details.
pub fn reject(code: &str, message: impl Into<String>) -> DomainRejection {
    DomainRejection {
        code: code.to_string(),
        message: message.into(),
        details: empty_value(),
    }
}
