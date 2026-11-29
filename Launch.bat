@echo off
setlocal
chcp 65001 >nul

set "PWSH="
where pwsh >nul 2>&1
if not errorlevel 1 (
    set "PWSH=pwsh"
) else if exist "%ProgramFiles%\PowerShell\7\pwsh.exe" (
    set "PWSH=%ProgramFiles%\PowerShell\7\pwsh.exe"
) else if exist "%LOCALAPPDATA%\Microsoft\WindowsApps\pwsh.exe" (
    set "PWSH=%LOCALAPPDATA%\Microsoft\WindowsApps\pwsh.exe"
)

if not defined PWSH (
    echo [ERROR] PowerShell 7.2 以降 ^(pwsh^) が見つかりませんでした。
    echo PowerShell 7 をインストールしてから再度実行してください。
    pause
    exit /b 1
)

set "SCRIPT=%~dp0tools\dev\Launch.ps1"
if not exist "%SCRIPT%" (
    echo [ERROR] 起動スクリプトが見つかりません: "%SCRIPT%"
    pause
    exit /b 1
)

"%PWSH%" -NoProfile -ExecutionPolicy Bypass -File "%SCRIPT%" %*
set "EXIT_CODE=%ERRORLEVEL%"

if not "%EXIT_CODE%"=="0" (
    echo.
    echo 起動に失敗しました ^(終了コード: %EXIT_CODE%^)。
    pause
)

exit /b %EXIT_CODE%
