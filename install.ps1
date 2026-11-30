[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\Pico")
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
if ($env:OS -ne "Windows_NT") { throw "This installer supports Windows only." }
$repoRoot = $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $repoRoot "Cargo.toml") -PathType Leaf)) { throw "Run this installer from the Pico source checkout." }
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw "Rust/Cargo is required. Install the stable Rust toolchain first: https://rustup.rs/" }
if (-not (Get-Command rustc -ErrorAction SilentlyContinue)) { throw "rustc was not found on PATH. Restart the terminal after installing Rust." }
$rustVersionText = (& rustc --version).Split()[1]
if ([version]$rustVersionText -lt [version]"1.88.0") { throw "Pico requires Rust 1.88 or newer. Found $rustVersionText." }
$stage = Join-Path $env:TEMP ("pico-install-" + [guid]::NewGuid().ToString("N"))
$backup = Join-Path $stage "backup"
$binNames = @("pico-cli.exe", "pico-desktop.exe")
$installed = @()
try {
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    New-Item -ItemType Directory -Path $backup -Force | Out-Null
    Write-Host "Building Pico (locked release dependencies)..."
    Push-Location $repoRoot
    try {
        & cargo build --locked --release --manifest-path (Join-Path $repoRoot "Cargo.toml") -p pico-cli -p pico-desktop
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed with exit code $LASTEXITCODE." }
    } finally { Pop-Location }
    foreach ($name in $binNames) {
        $source = Join-Path $repoRoot ("target\release\" + $name)
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Build did not produce required executable: $source" }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stage $name)
    }
    $configSource = Join-Path $repoRoot "configs\pico.toml"
    if (-not (Test-Path -LiteralPath $configSource -PathType Leaf)) { throw "Default configuration is missing: $configSource" }
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $configDir = Join-Path $InstallDir "configs"
    New-Item -ItemType Directory -Path $configDir -Force | Out-Null
    $installedConfig = Join-Path $configDir "pico.toml"
    if (-not (Test-Path -LiteralPath $installedConfig -PathType Leaf)) { Copy-Item -LiteralPath $configSource -Destination $installedConfig }
    foreach ($name in $binNames) {
        $target = Join-Path $InstallDir $name
        if (Test-Path -LiteralPath $target -PathType Leaf) { Copy-Item -LiteralPath $target -Destination (Join-Path $backup $name) }
    }
    try {
        foreach ($name in $binNames) {
            Copy-Item -LiteralPath (Join-Path $stage $name) -Destination (Join-Path $InstallDir $name) -Force
            $installed += $name
        }
    } catch {
        foreach ($name in $installed) {
            $target = Join-Path $InstallDir $name
            $old = Join-Path $backup $name
            if (Test-Path -LiteralPath $old -PathType Leaf) { Copy-Item -LiteralPath $old -Destination $target -Force }
            else { Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue }
        }
        throw
    }
    $launcher = @'
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$config = Join-Path $PSScriptRoot "configs\pico.toml"
$daemon = Start-Process -FilePath (Join-Path $PSScriptRoot "pico-cli.exe") -ArgumentList @("--config", ('"{0}"' -f $config), "daemon") -WorkingDirectory $PSScriptRoot -WindowStyle Hidden -PassThru
try {
    Start-Sleep -Milliseconds 1200
    if ($daemon.HasExited) { throw "Pico daemon exited during startup. Run pico-cli.exe doctor for diagnostics." }
    & (Join-Path $PSScriptRoot "pico-desktop.exe")
    if ($LASTEXITCODE -ne 0) { throw "Pico desktop exited with code $LASTEXITCODE." }
} finally {
    if ($daemon -and -not $daemon.HasExited) { Stop-Process -Id $daemon.Id -ErrorAction SilentlyContinue }
}
'@
    $launcherPath = Join-Path $InstallDir "Pico.ps1"
    Set-Content -LiteralPath $launcherPath -Value $launcher -Encoding UTF8
    $cmd = @("@echo off", "setlocal", 'powershell.exe -NoLogo -NoProfile -File "%~dp0Pico.ps1"') -join [Environment]::NewLine
    Set-Content -LiteralPath (Join-Path $InstallDir "Pico.cmd") -Value $cmd -Encoding ASCII

    # Start in the interactive user's logon session so microphone permissions
    # and the desktop audio stack are available. Never install a SYSTEM service.
    $taskName = "Pico Assistant (User)"
    $userId = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    $taskAction = New-ScheduledTaskAction -Execute "powershell.exe" -Argument ('-NoLogo -NoProfile -WindowStyle Hidden -ExecutionPolicy RemoteSigned -File "' + $launcherPath + '"')
    $taskTrigger = New-ScheduledTaskTrigger -AtLogOn -User $userId
    $taskPrincipal = New-ScheduledTaskPrincipal -UserId $userId -LogonType Interactive -RunLevel Limited
    $taskSettings = New-ScheduledTaskSettingsSet -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Seconds 0) -RestartCount 3 -RestartInterval (New-TimeSpan -Seconds 10) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName $taskName -Action $taskAction -Trigger $taskTrigger -Principal $taskPrincipal -Settings $taskSettings -Description "Starts the Pico assistant in the signed-in user session." -Force | Out-Null
    try {
        Start-ScheduledTask -TaskName $taskName
    } catch {
        Write-Warning "Pico is installed for automatic startup, but could not be started immediately: $_"
    }

    $uninstaller = Join-Path $repoRoot "uninstall.ps1"
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        Copy-Item -LiteralPath $uninstaller -Destination (Join-Path $InstallDir "Uninstall-Pico.ps1") -Force
    }
    Write-Host ""
    Write-Host "Pico installed to: $InstallDir" -ForegroundColor Green
    Write-Host "Launch with: $(Join-Path $InstallDir 'Pico.cmd')"
    Write-Host "Your existing configuration was preserved."
    Write-Host "Pico will start automatically when this user signs in (no administrator service)."
    Write-Host "For security, file access remains restricted to configured allowed_directories."
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
