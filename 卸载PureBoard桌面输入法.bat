@echo off
chcp 65001 >nul

setlocal
cd /d "%~dp0"

set "PB_CTL_EXE=%LOCALAPPDATA%\PureBoard\pureboard-win-ctl.exe"
if not exist "%PB_CTL_EXE%" (
    set "PB_CTL_EXE=%~dp0dist\pureboard-win-ctl.exe"
)
if not exist "%PB_CTL_EXE%" (
    echo [错误] 未找到 pureboard-win-ctl.exe。
    pause
    exit /b 1
)

echo 正在请求管理员权限卸载 PureBoard Windows TSF 输入法 ...
net session >nul 2>&1
if not errorlevel 1 (
    "%PB_CTL_EXE%" uninstall
) else (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "try { $p = Start-Process -FilePath $env:PB_CTL_EXE -ArgumentList 'uninstall' -Verb RunAs -Wait -PassThru; exit $p.ExitCode } catch { Write-Host '[已取消] 未通过 UAC 管理员授权。'; exit 1223 }"
)
set "UNINSTALL_RC=%ERRORLEVEL%"
if not "%UNINSTALL_RC%"=="0" (
    echo [提示] 卸载步骤未完成（退出码: %UNINSTALL_RC%）。请确认已允许 UAC 授权，或右键本脚本选择“以管理员身份运行”。
)

echo.
"%PB_CTL_EXE%" status
echo.
pause
