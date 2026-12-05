$ErrorActionPreference = "Stop"

# 1. Build the C# game logic into a zero-import WebAssembly Component.
$logic = Join-Path $PSScriptRoot "build/termfarm2_logic.wasm"
& (Join-Path $PSScriptRoot "../../../runtimes/dotnet/guest/build-guest.ps1") `
    -Project (Join-Path $PSScriptRoot "logic/TermFarm2.Logic.csproj") `
    -Output $logic

# 2. Package the logic component, canonical C# static data packs, and catalog.json.
dotnet run --project (Join-Path $PSScriptRoot "packager/TermFarm2.Packager.csproj") -c Release -- $logic (Join-Path $PSScriptRoot "../artifacts")
if ($LASTEXITCODE -ne 0) { throw "Failed packaging TermFarm2 artifacts" }
