$ErrorActionPreference = "Stop"

$msvcLibDirs = Get-ChildItem "C:\Program Files\Microsoft Visual Studio" -Recurse -Filter "msvcrt.lib" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\msvcrt\.lib$' } |
    Select-Object -ExpandProperty DirectoryName
$ucrtLibDirs = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Lib" -Recurse -Filter "ucrt.lib" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\ucrt\\x64\\ucrt\.lib$' } |
    Select-Object -ExpandProperty DirectoryName
$umLibDirs = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Lib" -Recurse -Filter "kernel32.lib" -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\um\\x64\\kernel32\.lib$' } |
    Select-Object -ExpandProperty DirectoryName

$discoveredLibs = @($msvcLibDirs) + @($ucrtLibDirs) + @($umLibDirs) | Select-Object -Unique
if ($discoveredLibs.Count -gt 0) {
    $env:LIB = ($discoveredLibs -join ";") + $(if ($env:LIB) { ";$env:LIB" } else { "" })
}

$wasmTools = Get-ChildItem "$env:USERPROFILE\.nuget\packages\bytecodealliance.componentize.dotnet.wasm.sdk" -Recurse -Filter "wasm-tools.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $wasmTools) {
    throw "Could not find wasm-tools.exe in NuGet cache. Restore a componentize-dotnet project first."
}

Push-Location $PSScriptRoot
try {
    cargo build --target wasm32-unknown-unknown --release
    if ($LASTEXITCODE -ne 0) { throw "Failed building wasi-deterministic-stub" }

    & $wasmTools component new `
        target/wasm32-unknown-unknown/release/wasi_deterministic_stub.wasm `
        -o wasi_deterministic_stub.wasm
    if ($LASTEXITCODE -ne 0) { throw "Failed encoding wasi_deterministic_stub.wasm component" }

    & $wasmTools strip --all wasi_deterministic_stub.wasm -o wasi_deterministic_stub.wasm
    if ($LASTEXITCODE -ne 0) { throw "Failed stripping wasi_deterministic_stub.wasm" }

    $item = Get-Item wasi_deterministic_stub.wasm
    Write-Output "Built deterministic zero-import WASI stub component: $($item.FullName) ($($item.Length) bytes)"
}
finally {
    Pop-Location
}
