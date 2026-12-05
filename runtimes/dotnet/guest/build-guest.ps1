# Builds a C# WasmGameQueue guest into a zero-import WebAssembly Component:
#   1. compile the project with NativeAOT-LLVM (wasi-wasm),
#   2. plug the deterministic WASI stub so no ambient imports remain,
#   3. strip custom sections.
param(
    [Parameter(Mandatory)] [string] $Project,
    [Parameter(Mandatory)] [string] $Output
)
$ErrorActionPreference = "Stop"

$wasmToolsDir = Get-ChildItem "$env:USERPROFILE\.nuget\packages\bytecodealliance.componentize.dotnet.wasm.sdk" -Recurse -Filter "wasm-tools*" -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -in @("wasm-tools.exe", "wasm-tools") } |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty DirectoryName
if (-not $wasmToolsDir) {
    throw "Could not find wasm-tools/wac in the NuGet cache. Restore a componentize-dotnet project first (dotnet restore $Project)."
}
$ext = if ($IsLinux -or $IsMacOS) { "" } else { ".exe" }
$wasmTools = Join-Path $wasmToolsDir "wasm-tools$ext"
$wac = Join-Path $wasmToolsDir "wac$ext"

$Project = (Resolve-Path $Project).Path
$Output = [System.IO.Path]::GetFullPath($Output)
New-Item -ItemType Directory -Force (Split-Path $Output) | Out-Null

dotnet build $Project -c Release
if ($LASTEXITCODE -ne 0) { throw "Failed building $Project" }

$assemblyName = (dotnet msbuild $Project -getProperty:AssemblyName).Trim()
$targetFramework = (dotnet msbuild $Project -getProperty:TargetFramework).Trim()
$core = Join-Path (Split-Path $Project) "bin/Release/$targetFramework/wasi-wasm/publish/$assemblyName.wasm"

$stub = Join-Path $PSScriptRoot "../../../tools/wasi-deterministic-stub/wasi_deterministic_stub.wasm"
$composed = [System.IO.Path]::ChangeExtension($Output, ".composed.wasm")
& $wac plug $core --plug $stub -o $composed
if ($LASTEXITCODE -ne 0) { throw "Failed composing $core with the WASI stub" }

& $wasmTools strip --all $composed -o $Output
if ($LASTEXITCODE -ne 0) { throw "Failed stripping composed component" }
