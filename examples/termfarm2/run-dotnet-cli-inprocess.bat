@echo off
rem Runs the TermFarm2 .NET Termina terminal UI with the C# game logic in-process (debuggable, no sandbox limits).
rem Extra arguments are passed to the game.
setlocal
dotnet run --project "%~dp0frontend\dotnet\src\TermFarm2.Cli\TermFarm2.Cli.csproj" -- --in-process-guest %*
exit /b %ERRORLEVEL%