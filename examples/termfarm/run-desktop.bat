@echo off
rem Runs the TermFarm Windows App SDK (WinUI 3) desktop app.
setlocal
dotnet run --project "%~dp0frontend\dotnet\src\TermFarm.App\TermFarm.App.csproj" -- %*
exit /b %ERRORLEVEL%
