# Builds the TermFarm web front-end into web/dist: the Rust crate compiled to wasm32 with its
# wasm-bindgen JavaScript glue, the static site in web/www and the game artifacts.
# Needs the wasm32-unknown-unknown Rust target and wasm-bindgen-cli at the version in
# web/Cargo.lock (on PATH, or set WASM_BINDGEN to its path).
param([string]$OutDir = (Join-Path $PSScriptRoot "dist"))
$ErrorActionPreference = "Stop"

Push-Location $PSScriptRoot
try {
    cargo build --release --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw "Failed building termfarm-web" }

    $bindgen = if ($env:WASM_BINDGEN) { $env:WASM_BINDGEN } else { "wasm-bindgen" }
    if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
    & $bindgen --target web --no-typescript --out-dir (Join-Path $OutDir "pkg") `
        target/wasm32-unknown-unknown/release/termfarm_web.wasm
    if ($LASTEXITCODE -ne 0) { throw "wasm-bindgen failed" }

    Copy-Item www/* $OutDir -Recurse
    Copy-Item ../../artifacts (Join-Path $OutDir "artifacts") -Recurse
    Write-Host "Built $OutDir. Serve it over HTTP, for example: python -m http.server -d `"$OutDir`""
}
finally {
    Pop-Location
}