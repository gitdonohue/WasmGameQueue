@echo off
rem Builds (first run) and runs the C++ TermFarm front-end. Extra arguments are passed to the game.
rem termbox2 needs a POSIX terminal, so on Windows only the headless mode runs: without arguments this
rem prints one frame of a fresh farm (--frame --new --no-save). Use run-cpp-cli.sh in WSL for the live TUI.
setlocal
set "ARGS=%*"
if "%ARGS%"=="" set "ARGS=--frame --new --no-save"
pwsh -NoProfile -Command "$ErrorActionPreference='Stop'; $here='%~dp0'; $rt=Join-Path $here '..\..\runtimes\cpp'; & (Join-Path $rt 'scripts\fetch-deps.ps1'); . (Join-Path $rt 'scripts\dev-env.ps1'); $b=Join-Path $here 'frontend\cpp\build'; cmake -S (Join-Path $here 'frontend\cpp') -B $b -G Ninja -DCMAKE_BUILD_TYPE=Release -DTERMFARM_BUILD_TESTS=OFF; if ($LASTEXITCODE) { exit $LASTEXITCODE }; cmake --build $b --target termfarm; if ($LASTEXITCODE) { exit $LASTEXITCODE }; [Console]::OutputEncoding=[Text.Encoding]::UTF8; & (Join-Path $b 'termfarm.exe') %ARGS%; exit $LASTEXITCODE"
exit /b %ERRORLEVEL%
