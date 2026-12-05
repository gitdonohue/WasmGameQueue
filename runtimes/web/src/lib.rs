//! Browser host runtime for WasmGameQueue.
//!
//! Re-exports the game-agnostic Rust runtime (sequencer, artifact store, catalog) built without
//! Wasmtime, plus [`BrowserComponentSandboxFactory`], which runs game logic components on the
//! browser's WebAssembly engine.

pub mod abi;
pub mod sandbox;
pub mod wit;

pub use sandbox::*;
pub use wasm_game_queue_runtime as runtime;
pub use wasm_game_queue_runtime::protocol;