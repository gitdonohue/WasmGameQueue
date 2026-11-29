$ErrorActionPreference = "Stop"

$wasmToolsDir = Get-ChildItem "$env:USERPROFILE\.nuget\packages\bytecodealliance.componentize.dotnet.wasm.sdk" -Recurse -Filter "wasm-tools*" -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -in @("wasm-tools.exe", "wasm-tools") } |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty DirectoryName
if (-not $wasmToolsDir) {
    throw "Could not find wasm-tools/wac in the NuGet cache. Restore a componentize-dotnet project first (dotnet restore logic/TermFarm2.Logic.csproj)."
}
$ext = if ($IsLinux -or $IsMacOS) { "" } else { ".exe" }
$wasmTools = Join-Path $wasmToolsDir "wasm-tools$ext"
$wac = Join-Path $wasmToolsDir "wac$ext"

Push-Location $PSScriptRoot
try {
    $buildDir = Join-Path $PSScriptRoot "build"
    New-Item -ItemType Directory -Force $buildDir | Out-Null

    # 1. Compile the C# game logic to a WASI-flavoured WebAssembly Component (NativeAOT-LLVM).
    dotnet build logic/TermFarm2.Logic.csproj -c Release
    if ($LASTEXITCODE -ne 0) { throw "Failed building TermFarm2.Logic" }

    $core = Join-Path $PSScriptRoot "logic/bin/Release/net10.0/wasi-wasm/publish/termfarm2_logic_core.wasm"

    # 2. Plug the deterministic WASI stub so the final component has zero ambient imports.
    $stub = Join-Path $PSScriptRoot "../../../tools/wasi-deterministic-stub/wasi_deterministic_stub.wasm"
    $composed = Join-Path $buildDir "termfarm2_composed.wasm"
    & $wac plug $core --plug $stub -o $composed
    if ($LASTEXITCODE -ne 0) { throw "Failed composing C# component with the WASI stub" }

    $logic = Join-Path $buildDir "termfarm2_logic.wasm"
    & $wasmTools strip --all $composed -o $logic
    if ($LASTEXITCODE -ne 0) { throw "Failed stripping composed component" }

    # 3. Package the logic component, canonical C# static data packs, and catalog.json.
    dotnet run --project packager/TermFarm2.Packager.csproj -c Release -- $logic (Join-Path $PSScriptRoot "../artifacts")
    if ($LASTEXITCODE -ne 0) { throw "Failed packaging TermFarm2 artifacts" }
}
finally {
    Pop-Location
}
