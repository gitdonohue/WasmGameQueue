@echo off
rem Regenerates the Rust and C# model codecs from model\termfarm2.wit. Pass -Check to only verify they are up to date.
setlocal
cd /d "%~dp0frontend\rust"
pwsh -NoProfile -Command ". ./env.ps1; & '%~dp0model\generate.ps1' %*; exit $LASTEXITCODE"
exit /b %ERRORLEVEL%
