[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\Pico")
)
$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if ($env:OS -ne "Windows_NT") { throw "This installer supports Windows only." }
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$repoRoot = $PSScriptRoot
if (-not (Test-Path -LiteralPath (Join-Path $repoRoot "Cargo.toml") -PathType Leaf)) { throw "Run this installer from the Pico source checkout." }

function Refresh-UserPath {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $machinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
    $env:Path = @($machinePath, $userPath, (Join-Path $env:USERPROFILE ".cargo\bin")) -join ";"
}
function Invoke-WingetInstall([string]$Id, [string[]]$ExtraArgs = @()) {
    if (-not (Get-Command winget.exe -ErrorAction SilentlyContinue)) {
        throw "Windows Package Manager (winget) is required to bootstrap dependencies. Install/update 'App Installer' from Microsoft Store, then rerun this installer."
    }
    Write-Host "Installing prerequisite: $Id" -ForegroundColor Cyan
    & winget.exe install --id $Id --exact --silent --accept-package-agreements --accept-source-agreements @ExtraArgs
    if ($LASTEXITCODE -ne 0) { throw "winget failed to install $Id (exit code $LASTEXITCODE)." }
}
function Test-MsvcBuildTools {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere)) { return $false }
    $installation = & $vswhere -latest -products "*" -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    return [bool]($installation -and $installation.Trim())
}
function Get-MsvcDevCmd {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path -LiteralPath $vswhere)) { throw "Visual Studio vswhere.exe was not found after installing Build Tools." }
    $installation = (& $vswhere -latest -products "*" -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath | Select-Object -First 1).Trim()
    if (-not $installation) { throw "The Visual Studio C++ installation path could not be resolved." }
    $devCmd = Join-Path $installation "Common7\Tools\VsDevCmd.bat"
    if (-not (Test-Path -LiteralPath $devCmd -PathType Leaf)) { throw "Visual Studio developer environment script is missing: $devCmd" }
    return $devCmd
}

# Install Rust automatically when it is absent. The rustup package is installed
# per-user; Visual Studio's native C++ workload is installed by Microsoft's
# supported Build Tools bootstrapper and may request Windows elevation.
if (-not (Get-Command rustup.exe -ErrorAction SilentlyContinue) -and -not (Test-Path (Join-Path $env:USERPROFILE ".cargo\bin\rustup.exe"))) {
    Invoke-WingetInstall "Rustlang.Rustup"
    Refresh-UserPath
}
if (-not (Test-MsvcBuildTools)) {
    Invoke-WingetInstall "Microsoft.VisualStudio.2022.BuildTools" @("--override", "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended")
    Refresh-UserPath
    if (-not (Test-MsvcBuildTools)) {
        throw "Visual Studio C++ Build Tools installation could not be verified. Reboot if the installer requested it, then rerun install.ps1."
    }
}

Refresh-UserPath
$rustup = Join-Path $env:USERPROFILE ".cargo\bin\rustup.exe"
if (Test-Path -LiteralPath $rustup) { $env:Path = (Join-Path $env:USERPROFILE ".cargo\bin") + ";" + $env:Path }
if (-not (Get-Command rustup.exe -ErrorAction SilentlyContinue)) { throw "rustup is still unavailable after installation. Open a new PowerShell window and rerun install.ps1." }
& rustup.exe toolchain install stable --profile minimal --component rustfmt --component clippy
if ($LASTEXITCODE -ne 0) { throw "rustup could not install the stable toolchain (exit code $LASTEXITCODE)." }
& rustup.exe default stable
if ($LASTEXITCODE -ne 0) { throw "rustup could not select the stable toolchain." }
& rustup.exe component add rustfmt clippy --toolchain stable
if ($LASTEXITCODE -ne 0) { throw "rustup could not install rustfmt and clippy." }
Refresh-UserPath
if (-not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) { throw "Cargo is unavailable after installing Rust. Restart PowerShell and rerun the installer." }

$rustVersionText = (& rustc.exe --version).Split()[1]
if ([version]$rustVersionText -lt [version]"1.88.0") { throw "Pico requires Rust 1.88 or newer. Found $rustVersionText." }

# Pin the wake worker to CPython 3.12, for which the selected CPU wheels exist.
$pythonVersion = $null
if (Get-Command py.exe -ErrorAction SilentlyContinue) {
    $pythonVersion = & py.exe -3.12 -c "import sys; print(f'{sys.version_info.major}.{sys.version_info.minor}')" 2>$null
}
if ($LASTEXITCODE -ne 0 -or -not $pythonVersion -or $pythonVersion.Trim() -ne "3.12") {
    Invoke-WingetInstall "Python.Python.3.12"
    Refresh-UserPath
    $pythonVersion = & py.exe -3.12 -c "import sys; print(f'{sys.version_info.major}.{sys.version_info.minor}')" 2>$null
}
if ($LASTEXITCODE -ne 0 -or -not $pythonVersion -or $pythonVersion.Trim() -ne "3.12") {
    throw "CPython 3.12 could not be verified after bootstrap. Install Python 3.12 and rerun install.ps1."
}

# Do not adopt an arbitrary directory or overwrite unrelated files. A manifest
# marks new installs; the previous complete Pico layout is accepted for upgrades.
$manifestPath = Join-Path $InstallDir ".pico-install-manifest"
$legacyInstall = (
    (Test-Path -LiteralPath (Join-Path $InstallDir "Pico.ps1") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "Pico.cmd") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "pico-cli.exe") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "pico-desktop.exe") -PathType Leaf)
)
$markedInstall = $false
if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
    $marker = (Get-Content -LiteralPath $manifestPath -Raw).Trim()
    if ($marker -ne "pico-installer-v1") { throw "Install directory has an unrecognized Pico manifest. No files were changed: $InstallDir" }
    $markedInstall = $true
}
$ownedLayout = $markedInstall -or $legacyInstall
foreach ($name in @("pico-cli.exe", "pico-desktop.exe", "pico-wakeword.py", "Pico.ps1", "Pico.cmd", "Uninstall-Pico.ps1")) {
    $candidate = Join-Path $InstallDir $name
    if ((Test-Path -LiteralPath $candidate) -and -not $ownedLayout) {
        throw "Refusing to overwrite an existing file not owned by Pico: $candidate. Choose another InstallDir with -InstallDir."
    }
}

$taskName = "Pico Assistant (User)"
$existingTask = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
if ($existingTask) {
    $expectedLauncher = Join-Path $InstallDir "Pico.ps1"
    $taskOwned = @($existingTask.Actions | Where-Object {
        $_.Arguments -and $_.Arguments.IndexOf($expectedLauncher, [System.StringComparison]::OrdinalIgnoreCase) -ge 0
    }).Count -gt 0
    if (-not $taskOwned) {
        throw "A different Windows Scheduled Task already uses the name '$taskName'. It was left untouched. Remove or rename that task, or choose a different task name."
    }
}

$stage = Join-Path $env:TEMP ("pico-install-" + [guid]::NewGuid().ToString("N"))
$backup = Join-Path $stage "backup"
$binNames = @("pico-cli.exe", "pico-desktop.exe")
$managedFiles = @("pico-cli.exe", "pico-desktop.exe", "pico-wakeword.py")
$installed = @()
$runtimeCreated = $false
try {
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    New-Item -ItemType Directory -Path $backup -Force | Out-Null
    Write-Host "Building Pico with locked release dependencies..." -ForegroundColor Cyan
    $vsDevCmd = Get-MsvcDevCmd
    $buildScriptPath = Join-Path $stage "build-pico.cmd"
    $buildScript = @"
@echo off
call "$vsDevCmd" -no_logo -arch=x64 -host_arch=x64
if errorlevel 1 exit /b %errorlevel%
cd /d "$repoRoot"
cargo.exe build --locked --release --manifest-path "$repoRoot\Cargo.toml" -p pico-cli -p pico-desktop
exit /b %errorlevel%
"@
    Set-Content -LiteralPath $buildScriptPath -Value $buildScript -Encoding ASCII
    & $env:ComSpec /d /c "`"$buildScriptPath`""
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed in the Visual Studio developer environment (exit code $LASTEXITCODE)." }

    foreach ($name in $binNames) {
        $source = Join-Path $repoRoot ("target\release\" + $name)
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Build did not produce required executable: $source" }
        Copy-Item -LiteralPath $source -Destination (Join-Path $stage $name)
    }
    $wakeWorkerSource = Join-Path $repoRoot "scripts\wakeword_service.py"
    $wakeRequirements = Join-Path $repoRoot "scripts\wakeword-requirements.txt"
    if (-not (Test-Path -LiteralPath $wakeWorkerSource -PathType Leaf) -or -not (Test-Path -LiteralPath $wakeRequirements -PathType Leaf)) {
        throw "Neural wake-word worker or pinned requirements are missing from the source checkout."
    }
    Copy-Item -LiteralPath $wakeWorkerSource -Destination (Join-Path $stage "pico-wakeword.py")

    # Reuse only an already-valid Pico venv. Never replace an unverified .runtime.
    $runtimeTarget = Join-Path $InstallDir ".runtime"
    $runtimePython = Join-Path $runtimeTarget "Scripts\python.exe"
    $runtimeStaged = $false
    if (Test-Path -LiteralPath $runtimeTarget) {
        $runtimeMarker = Join-Path $runtimeTarget ".pico-runtime-manifest"
        if (-not (Test-Path -LiteralPath $runtimePython -PathType Leaf) -or -not (Test-Path -LiteralPath $runtimeMarker -PathType Leaf)) {
            throw "Existing .runtime is not a verified Pico Python environment; it was left untouched: $runtimeTarget"
        }
        if ((Get-Content -LiteralPath $runtimeMarker -Raw).Trim() -ne "pico-wake-runtime-v1") {
            throw "Existing .runtime has an unrecognized ownership marker; it was left untouched: $runtimeTarget"
        }
        & $runtimePython -c "import importlib.metadata as m, numpy, sherpa_onnx; assert m.version('sherpa-onnx') == '2.0.3' and m.version('sentencepiece') == '0.2.3'"
        if ($LASTEXITCODE -ne 0) { throw "Existing wake runtime is incomplete or incompatible; it was left untouched: $runtimeTarget" }
    } else {
        $stagedRuntime = Join-Path $stage ".runtime"
        & py.exe -3.12 -m venv $stagedRuntime
        if ($LASTEXITCODE -ne 0) { throw "Could not create the isolated Pico Python runtime." }
        $stagedPython = Join-Path $stagedRuntime "Scripts\python.exe"
        & $stagedPython -m pip install --no-input --disable-pip-version-check -r $wakeRequirements
        if ($LASTEXITCODE -ne 0) { throw "Could not install the pinned offline wake-word runtime." }
        Set-Content -LiteralPath (Join-Path $stagedRuntime ".pico-runtime-manifest") -Value "pico-wake-runtime-v1" -NoNewline -Encoding ASCII
        & $stagedPython $wakeWorkerSource --self-test --verify-model --model-dir (Join-Path $InstallDir "data\wakeword\sherpa-kws") --phrase "Pico"
        if ($LASTEXITCODE -ne 0) { throw "Neural wake-word runtime validation failed." }
        $runtimeStaged = $true
    }
    $configSource = Join-Path $repoRoot "configs\pico.toml"
    if (-not (Test-Path -LiteralPath $configSource -PathType Leaf)) { throw "Default configuration is missing: $configSource" }
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    $configDir = Join-Path $InstallDir "configs"
    New-Item -ItemType Directory -Path $configDir -Force | Out-Null
    $installedConfig = Join-Path $configDir "pico.toml"
    if (-not (Test-Path -LiteralPath $installedConfig -PathType Leaf)) { Copy-Item -LiteralPath $configSource -Destination $installedConfig }

    Set-Content -LiteralPath "$manifestPath.pico-new" -Value "pico-installer-v1" -Encoding ASCII
    Move-Item -LiteralPath "$manifestPath.pico-new" -Destination $manifestPath -Force

    foreach ($name in $managedFiles) {
        $target = Join-Path $InstallDir $name
        if (Test-Path -LiteralPath $target -PathType Leaf) { Copy-Item -LiteralPath $target -Destination (Join-Path $backup $name) }
    }
    try {
        foreach ($name in $managedFiles) {
            $target = Join-Path $InstallDir $name
            $temporary = "$target.pico-new"
            Copy-Item -LiteralPath (Join-Path $stage $name) -Destination $temporary -Force
            Move-Item -LiteralPath $temporary -Destination $target -Force
            $installed += $name
        }
        if ($runtimeStaged) {
            Move-Item -LiteralPath (Join-Path $stage ".runtime") -Destination $runtimeTarget
            $runtimeCreated = $true
        }
    } catch {
        foreach ($name in $installed) {
            $target = Join-Path $InstallDir $name
            $old = Join-Path $backup $name
            if (Test-Path -LiteralPath $old -PathType Leaf) { Copy-Item -LiteralPath $old -Destination $target -Force }
            else { Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue }
        }
        if ($runtimeCreated) { Remove-Item -LiteralPath $runtimeTarget -Recurse -Force -ErrorAction SilentlyContinue }
        throw
    }

    $launcher = @'
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$config = Join-Path $PSScriptRoot "configs\pico.toml"
$daemon = Start-Process -FilePath (Join-Path $PSScriptRoot "pico-cli.exe") -ArgumentList @("--config", ('"' + $config + '"'), "daemon") -WorkingDirectory $PSScriptRoot -WindowStyle Hidden -PassThru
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
    $launcherTemporary = "$launcherPath.pico-new"
    Set-Content -LiteralPath $launcherTemporary -Value $launcher -Encoding UTF8
    Move-Item -LiteralPath $launcherTemporary -Destination $launcherPath -Force
    $cmd = @("@echo off", "setlocal", 'powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0Pico.ps1"') -join [Environment]::NewLine
    $cmdPath = Join-Path $InstallDir "Pico.cmd"
    $cmdTemporary = "$cmdPath.pico-new"
    Set-Content -LiteralPath $cmdTemporary -Value $cmd -Encoding ASCII
    Move-Item -LiteralPath $cmdTemporary -Destination $cmdPath -Force
    $taskName = "Pico Assistant (User)"
    $userId = [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    $taskAction = New-ScheduledTaskAction -Execute "powershell.exe" -Argument ('-NoLogo -NoProfile -WindowStyle Hidden -ExecutionPolicy RemoteSigned -File "' + $launcherPath + '"')
    $taskTrigger = New-ScheduledTaskTrigger -AtLogOn -User $userId
    $taskPrincipal = New-ScheduledTaskPrincipal -UserId $userId -LogonType Interactive -RunLevel Limited
    $taskSettings = New-ScheduledTaskSettingsSet -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Seconds 0) -RestartCount 3 -RestartInterval (New-TimeSpan -Seconds 10) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
    Register-ScheduledTask -TaskName $taskName -Action $taskAction -Trigger $taskTrigger -Principal $taskPrincipal -Settings $taskSettings -Description "Starts the Pico assistant in the signed-in user session." -Force | Out-Null
    try { Start-ScheduledTask -TaskName $taskName }
    catch { Write-Warning "Pico is installed for automatic startup, but could not be started immediately: $_" }

    $uninstaller = Join-Path $repoRoot "uninstall.ps1"
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        $uninstallerTarget = Join-Path $InstallDir "Uninstall-Pico.ps1"
        Copy-Item -LiteralPath $uninstaller -Destination "$uninstallerTarget.pico-new" -Force
        Move-Item -LiteralPath "$uninstallerTarget.pico-new" -Destination $uninstallerTarget -Force
    }
    Write-Host ""
    Write-Host "Pico installed to: $InstallDir" -ForegroundColor Green
    Write-Host "Rust toolchain: $(& rustc.exe --version)"
    Write-Host "Launch with: $(Join-Path $InstallDir 'Pico.cmd')"
    Write-Host "Your existing configuration was preserved."
    Write-Host "Pico starts automatically when this user signs in (no SYSTEM service)."
    Write-Host "File access remains restricted to configured allowed_directories."
    Write-Host "Wake engine: Sherpa-ONNX neural KWS (English, CPU, no voice enrollment)."
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
