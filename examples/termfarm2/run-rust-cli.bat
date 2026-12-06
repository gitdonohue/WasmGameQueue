@echo off
rem Runs the TermFarm2 terminal UI. Extra arguments are passed to the game.
setlocal
cd /d "%~dp0frontend\rust"
pwsh -NoProfile -Command ". ./env.ps1; cargo run --release -p termfarm2-cli -- %*; exit $LASTEXITCODE"
exit /b %ERRORLEVEL%
