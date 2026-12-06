@echo off
rem Builds the TermFarm web front-end into frontend\web\dist (see frontend\web\README.md).
setlocal
cd /d "%~dp0frontend\rust"
pwsh -NoProfile -Command ". ./env.ps1; & '%~dp0frontend\web\build.ps1' %*; exit $LASTEXITCODE"
exit /b %ERRORLEVEL%