[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\Pico"),
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest
$taskName = "Pico Assistant (User)"

try {
    Stop-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
} catch {
    Write-Warning "Could not remove scheduled startup task: $_"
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

if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    Write-Host "Pico binaries are already absent."
    exit 0
}

if ($PurgeData) {
    Remove-Item -LiteralPath $InstallDir -Recurse -Force
    Write-Host "Pico binaries and user data removed from $InstallDir."
    exit 0
}

foreach ($name in @("pico-cli.exe", "pico-desktop.exe", "Pico.ps1", "Pico.cmd", "Uninstall-Pico.ps1")) {
    Remove-Item -LiteralPath (Join-Path $InstallDir $name) -Force -ErrorAction SilentlyContinue
}

Write-Host "Pico startup task and executables removed."
Write-Host "User configuration, models, logs and data were preserved in: $InstallDir"
Write-Host "Use -PurgeData only when you explicitly want to erase that data."
