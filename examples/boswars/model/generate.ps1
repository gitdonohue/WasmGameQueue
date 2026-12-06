# SPDX-License-Identifier: GPL-2.0-only
# BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
# assets or source code; see NOTICE.md for attribution and licensing details.

param(
    # Fail if a generated file is out of date instead of rewriting it.
    [switch]$Check
)
$ErrorActionPreference = "Stop"

# Generates the typed BosWars model codecs from boswars.wit (see tools/wit-model-gen/README.md).
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$generator = Join-Path $PSScriptRoot "../../../tools/wit-model-gen/Cargo.toml"

$arguments = @(
    (Join-Path $PSScriptRoot "boswars.wit"),
    "--binary",
    "--rust", (Join-Path $root "frontend/web/crates/model/src/model.generated.rs"),
    "--rust-protocol", "wasm_game_queue_protocol",
    "--rust-guest", (Join-Path $root "gamelogic/logic/src/model.generated.rs"),
    "--js", (Join-Path $root "frontend/web/www/model.generated.js")
)
if ($Check) { $arguments += "--check" }

cargo run --quiet --release --manifest-path $generator -- @arguments
if ($LASTEXITCODE -ne 0) { throw "wit-model-gen failed" }
