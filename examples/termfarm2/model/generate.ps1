param(
    # Fail if a generated file is out of date instead of rewriting it.
    [switch]$Check
)
$ErrorActionPreference = "Stop"

# Generates the typed TermFarm2 model codecs from termfarm2.wit (see tools/wit-model-gen/README.md).
$root = Resolve-Path (Join-Path $PSScriptRoot "..")
$generator = Join-Path $PSScriptRoot "../../../tools/wit-model-gen/Cargo.toml"

$arguments = @(
    (Join-Path $PSScriptRoot "termfarm2.wit"),
    "--binary",
    "--rust", (Join-Path $root "frontend/rust/crates/client/src/model.generated.rs"),
    "--rust-protocol", "wasm_game_queue_runtime::protocol",
    "--csharp-guest", (Join-Path $root "gamelogic/logic/TermFarm2.Model.generated.cs"),
    "--guest-namespace", "TermFarm2.Logic.Model",
    "--csharp-host", (Join-Path $PSScriptRoot "TermFarm2.Model.generated.cs"),
    "--host-namespace", "TermFarm2.Model"
)
if ($Check) { $arguments += "--check" }

cargo run --quiet --release --manifest-path $generator -- @arguments
if ($LASTEXITCODE -ne 0) { throw "wit-model-gen failed" }
