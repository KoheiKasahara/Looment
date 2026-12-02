@echo off
setlocal DisableDelayedExpansion
call "%~dp0dev\Find-PowerShell.cmd"
if errorlevel 1 exit /b 1

"%LOOMENT_PWSH%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0release\Package.ps1" %*
exit /b %ERRORLEVEL%
