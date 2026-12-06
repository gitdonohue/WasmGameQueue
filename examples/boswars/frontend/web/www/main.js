// SPDX-License-Identifier: GPL-2.0-only
// BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
// assets or source code; see NOTICE.md for attribution and licensing details.

// The whole front-end (canvas renderer, HUD, input, persistence and worker protocol) is Rust.
// This module only instantiates it.
import init from './pkg/boswars_web.js';

await init();
