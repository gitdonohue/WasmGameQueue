# Imports the MSVC x64 build environment into the current PowerShell session (Windows only), so that
# `cmake`/`cl` work from a plain prompt. Dot-source it: `. runtimes/cpp/scripts/dev-env.ps1`.
# Does nothing when cl.exe is already on PATH (for example in a Developer prompt).
if (Get-Command cl.exe -ErrorAction SilentlyContinue) { return }

$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$candidates = @()
if (Test-Path $vswhere) {
    $candidates += & $vswhere -all -products * -property installationPath
}
$candidates += Get-ChildItem "C:\Program Files\Microsoft Visual Studio", "C:\Program Files (x86)\Microsoft Visual Studio" -Directory -ErrorAction SilentlyContinue |
    ForEach-Object { Get-ChildItem $_.FullName -Directory -ErrorAction SilentlyContinue } | ForEach-Object { $_.FullName }

$vcvars = $candidates | ForEach-Object { Join-Path $_ "VC\Auxiliary\Build\vcvarsall.bat" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $vcvars) { Write-Warning "vcvarsall.bat not found; install the 'Desktop development with C++' workload."; return }

$script = Join-Path $env:TEMP "wgq-vcvars.bat"
Set-Content $script "@echo off`r`ncall `"$vcvars`" x64 >nul`r`nset"
cmd /c $script | ForEach-Object {
    if ($_ -match '^([^=]+)=(.*)$') { Set-Item "env:$($Matches[1])" $Matches[2] }
}

if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    # Some partial installs leave the compiler directory off PATH; derive it from INCLUDE.
    $include = $env:INCLUDE -split ';' | Where-Object { $_ -match 'VC\\Tools\\MSVC\\[^\\]+\\include$' } | Select-Object -First 1
    if ($include) {
        $root = Split-Path $include -Parent
        foreach ($hostDir in "Hostx64", "Hostx86") {
            $bin = Join-Path $root "bin\$hostDir\x64"
            if (Test-Path (Join-Path $bin "cl.exe")) { $env:PATH = "$bin;$env:PATH"; break }
        }
    }
}

$hasCrtLibs = $env:LIB -split ';' | Where-Object { $_ -and (Test-Path (Join-Path $_ "oldnames.lib")) }
if (-not $hasCrtLibs) {
    # Partial installs keep the x64 CRT import libraries in a different MSVC version's onecore folder.
    $crt = Get-ChildItem "C:\Program Files\Microsoft Visual Studio", "C:\Program Files (x86)\Microsoft Visual Studio" -Recurse -Filter oldnames.lib -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\oldnames\.lib$' } | Select-Object -First 1
    if ($crt) { $env:LIB = "$($env:LIB);$($crt.DirectoryName)" }
}

if (-not (Get-Command cmake.exe -ErrorAction SilentlyContinue)) {
    $pipScripts = Join-Path $env:APPDATA "Python\Python*\Scripts"
    Get-Item $pipScripts -ErrorAction SilentlyContinue | Select-Object -First 1 | ForEach-Object { $env:PATH = "$($_.FullName);$env:PATH" }
}
