@echo off
chcp 65001 >nul

setlocal
cd /d "%~dp0"

set "CTL_EXE=%~dp0dist\pureboard-win-ctl.exe"
if not exist "%CTL_EXE%" (
    set "CTL_EXE=%~dp0target\release\pureboard-win-ctl.exe"
)
if not exist "%CTL_EXE%" (
    set "CTL_EXE=%~dp0target\x86_64-pc-windows-msvc\release\pureboard-win-ctl.exe"
)
if not exist "%CTL_EXE%" (
    echo [错误] 未找到 pureboard-win-ctl.exe，请先完成编译构建。
    pause
    exit /b 1
)

echo [1/2] 正在部署 PureBoard 运行时与词库到 %%LOCALAPPDATA%%\PureBoard ...
"%CTL_EXE%" deploy
if errorlevel 1 (
    echo [错误] 运行时部署失败，请查看上方提示。
    pause
    exit /b 1
)

echo.
echo [2/2] 正在请求管理员权限注册 PureBoard Windows TSF 输入法 ...
set "PB_CTL_EXE=%LOCALAPPDATA%\PureBoard\pureboard-win-ctl.exe"
net session >nul 2>&1
if not errorlevel 1 (
    "%PB_CTL_EXE%" install
) else (
    powershell -NoProfile -ExecutionPolicy Bypass -Command "try { $p = Start-Process -FilePath $env:PB_CTL_EXE -ArgumentList 'install' -Verb RunAs -Wait -PassThru; exit $p.ExitCode } catch { Write-Host '[已取消] 未通过 UAC 管理员授权。'; exit 1223 }"
)
set "INSTALL_RC=%ERRORLEVEL%"
if not "%INSTALL_RC%"=="0" (
    echo [提示] 注册步骤未完成（退出码: %INSTALL_RC%）。请确认已允许 UAC 授权，或右键本脚本选择“以管理员身份运行”。
)

echo.
"%PB_CTL_EXE%" status
echo.
if "%INSTALL_RC%"=="0" (
    echo [完成] PureBoard 极简全拼已注册生效，可用 Win+Space 切换。
)
pause
