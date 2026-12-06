#!/usr/bin/env pwsh
# Downloads the third-party dependencies of the C++ runtime and the TermFarm C++ front-end into
# runtimes/cpp/third_party/ (ignored by git):
#   - the Wasmtime C API (prebuilt release for this platform)
#   - termbox2.h, the single-header TUI library used by the TermFarm front-end
# Usage: pwsh runtimes/cpp/scripts/fetch-deps.ps1 [-WasmtimeVersion v51.0.0] [-Force]
param(
    [string]$WasmtimeVersion = "v51.0.0",
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$thirdParty = Join-Path $PSScriptRoot "..\third_party"
New-Item -ItemType Directory -Force $thirdParty | Out-Null
$thirdParty = (Resolve-Path $thirdParty).Path

$arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
$cpu = if ($arch -eq "arm64") { "aarch64" } else { "x86_64" }
if ($IsWindows -or $env:OS -eq "Windows_NT") { $target = "$cpu-windows"; $ext = "zip" }
elseif ($IsMacOS) { $target = "$cpu-macos"; $ext = "tar.xz" }
else { $target = "$cpu-linux"; $ext = "tar.xz" }

$name = "wasmtime-$WasmtimeVersion-$target-c-api"
$destination = Join-Path $thirdParty $name
if ((Test-Path (Join-Path $destination "include\wasmtime.h")) -and -not $Force) {
    Write-Host "Wasmtime C API already present: $destination"
} else {
    $archive = Join-Path $thirdParty "$name.$ext"
    $url = "https://github.com/bytecodealliance/wasmtime/releases/download/$WasmtimeVersion/$name.$ext"
    Write-Host "Downloading $url"
    Invoke-WebRequest $url -OutFile $archive
    if (Test-Path $destination) { Remove-Item -Recurse -Force $destination }
    if ($ext -eq "zip") { Expand-Archive $archive -DestinationPath $thirdParty -Force }
    else { tar -xf $archive -C $thirdParty }
    Remove-Item $archive
    Write-Host "Extracted to $destination"
}

$termbox = Join-Path $thirdParty "termbox2.h"
if ((Test-Path $termbox) -and -not $Force) {
    Write-Host "termbox2.h already present: $termbox"
} else {
    Write-Host "Downloading termbox2.h"
    Invoke-WebRequest "https://raw.githubusercontent.com/termbox/termbox2/master/termbox2.h" -OutFile $termbox
}
