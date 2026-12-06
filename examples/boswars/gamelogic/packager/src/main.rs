// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

use boswars_data::{GAME_ID, build_bootstrap_packs, build_live_ops_overlays};
use wasm_game_queue_packager::{Catalog, run_from_args};

fn main() {
    run_from_args(&Catalog {
        game_id: GAME_ID,
        logic_file: "boswars_logic.wasm",
        bootstrap_packs: build_bootstrap_packs(),
        live_ops_overlays: build_live_ops_overlays(),
    });
}
