param(
    # Fail if a generated file is out of date instead of rewriting it.
    [switch]$Check
)
$ErrorActionPreference = "Stop"

# Generates the typed TermFarm model codecs from termfarm.wit (see tools/wit-model-gen/README.md).
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$generator = Join-Path $PSScriptRoot "../../../tools/wit-model-gen/Cargo.toml"
$wit = Join-Path $PSScriptRoot "termfarm.wit"

function Invoke-Generator([string[]]$arguments) {
    if ($Check) { $arguments += "--check" }
    cargo run --quiet --release --manifest-path $generator -- $wit "--binary" @arguments
    if ($LASTEXITCODE -ne 0) { throw "wit-model-gen failed" }
}

# Rust guest, Rust client and .NET client.
Invoke-Generator @(
    "--rust-guest", (Join-Path $root "gamelogic/logic/src/model.generated.rs"),
    "--rust", (Join-Path $root "frontend/rust/crates/client/src/model.generated.rs"),
    "--rust-protocol", "wasm_game_queue_runtime::protocol",
    "--csharp-host", (Join-Path $PSScriptRoot "TermFarm.Model.generated.cs"),
    "--host-namespace", "TermFarm.Model"
)

# C++ client of the C++20 runtime (examples/termfarm/frontend/cpp).
Invoke-Generator @(
    "--cpp", (Join-Path $root "frontend/cpp/src/model.generated.hpp"),
    "--cpp-namespace", "termfarm::model"
)

# Static data packager, which depends on the protocol crate directly.
Invoke-Generator @(
    "--rust", (Join-Path $root "gamelogic/data/src/model.generated.rs"),
    "--rust-protocol", "wasm_game_queue_protocol"
)

# JavaScript codecs of the web front-end, which reads the farm view bytes directly.
Invoke-Generator @(
    "--js", (Join-Path $root "frontend/web/www/model.generated.js")
)
