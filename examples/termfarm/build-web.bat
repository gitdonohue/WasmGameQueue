@echo off
rem Builds the TermFarm web front-end into web\dist (see web\README.md).
setlocal
cd /d "%~dp0rust"
pwsh -NoProfile -Command ". ./env.ps1; & '%~dp0web\build.ps1' %*; exit $LASTEXITCODE"
exit /b %ERRORLEVEL%