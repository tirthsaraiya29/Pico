@echo off
setlocal enabledelayedexpansion

set "MODE=release"
set "ACTION=install"
set "INSTALL_DIR=%LOCALAPPDATA%\Programs\Pico"
set "CONFIG_DIR=%APPDATA%\Pico"

:parse_args
if "%~1"=="" goto run
if /I "%~1"=="--debug" set "MODE=debug"
if /I "%~1"=="--release" set "MODE=release"
if /I "%~1"=="--uninstall" set "ACTION=uninstall"
if /I "%~1"=="--help" goto usage
shift
goto parse_args

:usage
echo Pico 2.0 Windows Source Build ^& Installer
echo Usage: build.bat [--release ^| --debug] [--uninstall] [--help]
exit /b 0

:run
if /I "%ACTION%"=="uninstall" (
    echo Uninstalling Pico binaries from "%INSTALL_DIR%"...
    if exist "%INSTALL_DIR%\pico.exe" del /f /q "%INSTALL_DIR%\pico.exe"
    if exist "%INSTALL_DIR%\pico-gui.exe" del /f /q "%INSTALL_DIR%\pico-gui.exe"
    echo Preserved user configuration in "%CONFIG_DIR%".
    exit /b 0
)

where cargo >nul 2>nul || (echo Error: Rust cargo not found. Install from https://rustup.rs & exit /b 1)
where rustc >nul 2>nul || (echo Error: rustc not found. & exit /b 1)

echo Building Pico from source (%MODE%)...
if /I "%MODE%"=="release" (
    cargo build --release --locked --bin pico --bin pico-gui
    set "SRC_BIN=target\release"
) else (
    cargo build --locked --bin pico --bin pico-gui
    set "SRC_BIN=target\debug"
)
if errorlevel 1 exit /b 1

if not exist "%INSTALL_DIR%" mkdir "%INSTALL_DIR%"
if not exist "%CONFIG_DIR%" mkdir "%CONFIG_DIR%"

if exist "%INSTALL_DIR%\pico.exe" copy /Y "%INSTALL_DIR%\pico.exe" "%INSTALL_DIR%\pico.exe.bak" >nul
if exist "%INSTALL_DIR%\pico-gui.exe" copy /Y "%INSTALL_DIR%\pico-gui.exe" "%INSTALL_DIR%\pico-gui.exe.bak" >nul

copy /Y "%SRC_BIN%\pico.exe" "%INSTALL_DIR%\pico.exe" >nul || goto rollback
copy /Y "%SRC_BIN%\pico-gui.exe" "%INSTALL_DIR%\pico-gui.exe" >nul || goto rollback

if not exist "%CONFIG_DIR%\pico.toml" (
    copy /Y "configs\pico.toml" "%CONFIG_DIR%\pico.toml" >nul
)

echo Pico (%MODE%) built and installed to "%INSTALL_DIR%".
exit /b 0

:rollback
echo Install failed; rolling back previous binaries...
if exist "%INSTALL_DIR%\pico.exe.bak" move /Y "%INSTALL_DIR%\pico.exe.bak" "%INSTALL_DIR%\pico.exe" >nul
if exist "%INSTALL_DIR%\pico-gui.exe.bak" move /Y "%INSTALL_DIR%\pico-gui.exe.bak" "%INSTALL_DIR%\pico-gui.exe" >nul
exit /b 1
