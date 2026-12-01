[CmdletBinding()]
param(
    [string]$InstallDir = $(if (Test-Path -LiteralPath (Join-Path $PSScriptRoot ".pico-install-manifest") -PathType Leaf) { $PSScriptRoot } else { Join-Path $env:LOCALAPPDATA "Programs\Pico" }),
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$taskName = "Pico Assistant (User)"
if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    Write-Host "Pico install directory is already absent."
    exit 0
}
$manifestPath = Join-Path $InstallDir ".pico-install-manifest"
$markerOwned = $false
if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
    $markerOwned = (Get-Content -LiteralPath $manifestPath -Raw).Trim() -eq "pico-installer-v1"
}
$legacyOwned = (
    (Test-Path -LiteralPath (Join-Path $InstallDir "Pico.ps1") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "Pico.cmd") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "pico-cli.exe") -PathType Leaf) -and
    (Test-Path -LiteralPath (Join-Path $InstallDir "pico-desktop.exe") -PathType Leaf)
)
if (-not $markerOwned -and -not $legacyOwned) {
    Write-Warning "No verifiable Pico installation marker was found. Nothing was removed."
    exit 1
}

# Remove the startup task only when its action points into this exact install.
$task = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
if ($task) {
    $expectedLauncher = Join-Path $InstallDir "Pico.ps1"
    $taskOwned = @($task.Actions | Where-Object {
        $_.Arguments -and $_.Arguments.IndexOf($expectedLauncher, [System.StringComparison]::OrdinalIgnoreCase) -ge 0
    }).Count -gt 0
    if ($taskOwned) {
        Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
    } else {
        Write-Warning "A Scheduled Task named '$taskName' points elsewhere. It was left untouched."
    }
}

# Stop only processes whose executable path belongs to this install directory.
foreach ($processName in @("pico-cli", "pico-desktop")) {
    Get-Process -Name $processName -ErrorAction SilentlyContinue | ForEach-Object {
        try {
            $processPath = $_.Path
            if ($processPath -and $processPath.StartsWith(
                $InstallDir.TrimEnd('\') + '\',
                [System.StringComparison]::OrdinalIgnoreCase
            )) {
                Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
            }
        } catch {
            Write-Warning "Could not stop Pico process $($_.Id): $_"
        }
    }
}

if ($PurgeData) {
    Remove-Item -LiteralPath $InstallDir -Recurse -Force
    Write-Host "Pico binaries and user data removed from $InstallDir."
    exit 0
}

foreach ($name in @("pico-cli.exe", "pico-desktop.exe", "pico-wakeword.py", "Pico.ps1", "Pico.cmd")) {
    Remove-Item -LiteralPath (Join-Path $InstallDir $name) -Force -ErrorAction SilentlyContinue
}
$runtimeMarker = Join-Path $InstallDir ".runtime\.pico-runtime-manifest"
if ((Test-Path -LiteralPath $runtimeMarker -PathType Leaf) -and
    ((Get-Content -LiteralPath $runtimeMarker -Raw).Trim() -eq "pico-wake-runtime-v1")) {
    Remove-Item -LiteralPath (Join-Path $InstallDir ".runtime") -Recurse -Force
}

Write-Host "Pico startup task and executables removed."
Write-Host "User configuration, models, logs and data were preserved in: $InstallDir"
Write-Host "The ownership marker and uninstaller remain so this operation can be safely repeated or fully purged later."
Write-Host "Use -PurgeData only when you explicitly want to erase that data."
