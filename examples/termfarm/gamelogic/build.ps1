$ErrorActionPreference = "Stop"

# Auto-discover MSVC (including lib\x64 and lib\onecore\x64) and Windows SDK lib paths if LIB is unset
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

Push-Location $PSScriptRoot
try {
    cargo test -p termfarm-data
    if ($LASTEXITCODE -ne 0) { throw "Failed testing termfarm-data" }

    cargo build -p termfarm-logic --target wasm32-unknown-unknown --release
    if ($LASTEXITCODE -ne 0) { throw "Failed building termfarm-logic" }

    cargo run -p termfarm-packager --release -- `
        target/wasm32-unknown-unknown/release/termfarm_logic.wasm `
        ../artifacts
    if ($LASTEXITCODE -ne 0) { throw "Failed packaging TermFarm WASM component and static data artifacts" }
}
finally {
    Pop-Location
}
