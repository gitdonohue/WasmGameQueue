@echo off
rem Runs the TermFarm .NET Termina terminal UI. Extra arguments are passed to the game.
setlocal
dotnet run --project "%~dp0frontend\dotnet\src\TermFarm.Cli\TermFarm.Cli.csproj" -- %*
exit /b %ERRORLEVEL%
