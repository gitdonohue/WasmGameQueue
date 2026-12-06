# SPDX-License-Identifier: GPL-2.0-only
# BosWars Web, a WasmGameQueue example. It is inspired by Bos Wars but contains no Bos Wars
# assets or source code; see NOTICE.md for attribution and licensing details.

# Builds the BosWars site into web/dist: both Rust wasm modules and their wasm-bindgen glue, the
# static UI in web/www, and the game artifacts. Needs the wasm32-unknown-unknown Rust target and
# wasm-bindgen-cli at the version in Cargo.lock (on PATH, or set WASM_BINDGEN to its path).
param([string]$OutDir = (Join-Path $PSScriptRoot "dist"))
$ErrorActionPreference = "Stop"

Push-Location $PSScriptRoot
try {
    . ./env.ps1
    cargo build --release --target wasm32-unknown-unknown -p boswars-web -p boswars-session
    if ($LASTEXITCODE -ne 0) { throw "Failed building the BosWars wasm front-end" }

    $bindgen = if ($env:WASM_BINDGEN) { $env:WASM_BINDGEN } else { "wasm-bindgen" }
    if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
    & $bindgen --target web --no-typescript --out-dir (Join-Path $OutDir "pkg") `
        target/wasm32-unknown-unknown/release/boswars_web.wasm
    if ($LASTEXITCODE -ne 0) { throw "wasm-bindgen failed for the UI" }
    & $bindgen --target web --no-typescript --out-dir (Join-Path $OutDir "pkg-session") `
        target/wasm32-unknown-unknown/release/boswars_session.wasm
    if ($LASTEXITCODE -ne 0) { throw "wasm-bindgen failed for the session worker" }

    Copy-Item www/* $OutDir -Recurse
    Copy-Item ../../NOTICE.md,../../LICENSE $OutDir
    Copy-Item ../../artifacts (Join-Path $OutDir "artifacts") -Recurse
    Write-Host "Built $OutDir. Serve it over HTTP, for example: python -m http.server -d `"$OutDir`""
}
finally {
    Pop-Location
}
