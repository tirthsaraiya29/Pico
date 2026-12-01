@echo off
setlocal
cd /d "%~dp0"

echo Installing Pico and checking all prerequisites...
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1"
if errorlevel 1 (
    echo.
    echo Pico installation failed. Review the error above and rerun this installer.
    exit /b 1
)

echo.
echo Pico installation completed. The per-user startup task has been registered and started.
echo Launch Pico from: "%LOCALAPPDATA%\Programs\Pico\Pico.cmd"
