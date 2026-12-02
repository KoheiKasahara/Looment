@echo off
set "LOOMENT_PWSH="
where.exe /q pwsh.exe
if not errorlevel 1 (
    set "LOOMENT_PWSH=pwsh.exe"
) else if exist "%ProgramFiles%\PowerShell\7\pwsh.exe" (
    set "LOOMENT_PWSH=%ProgramFiles%\PowerShell\7\pwsh.exe"
) else if exist "%LOCALAPPDATA%\Microsoft\WindowsApps\pwsh.exe" (
    set "LOOMENT_PWSH=%LOCALAPPDATA%\Microsoft\WindowsApps\pwsh.exe"
)

if defined LOOMENT_PWSH exit /b 0
>&2 echo [ERROR] Install x64 PowerShell 7.2 or later, then run this command again.
exit /b 1
