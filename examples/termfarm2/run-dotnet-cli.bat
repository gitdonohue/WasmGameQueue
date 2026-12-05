@echo off
rem Runs the TermFarm2 .NET Termina terminal UI. Extra arguments are passed to the game.
setlocal
dotnet run --project "%~dp0dotnet\src\TermFarm2.Cli\TermFarm2.Cli.csproj" -- %*
exit /b %ERRORLEVEL%