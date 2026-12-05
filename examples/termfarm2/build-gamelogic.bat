@echo off
rem Rebuilds the C# game logic component and static data packs into artifacts\.
setlocal
pwsh -NoProfile -File "%~dp0gamelogic\build.ps1"
exit /b %ERRORLEVEL%