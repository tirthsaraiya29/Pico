param(
    [ValidateSet("x86_64", "aarch64")]
    [string]$Arch = "x86_64",
    [ValidateSet("release", "debug")]
    [string]$Profile = "release"
)
$ErrorActionPreference = "Stop"
$Target = if ($Arch -eq "aarch64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
$OutDir = "dist\windows-$Arch-$Profile"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$BinDir = "target\$Target\$Profile"
if (-not (Test-Path "$BinDir\pico.exe")) { $BinDir = "target\$Profile" }
Copy-Item "$BinDir\pico.exe" "$OutDir\pico.exe" -Force
Copy-Item "$BinDir\pico-gui.exe" "$OutDir\pico-gui.exe" -Force
Copy-Item "configs\pico.toml" "$OutDir\pico.toml.default" -Force
Copy-Item "LICENSE" "$OutDir\LICENSE" -Force
Copy-Item "packaging\windows\pico.manifest" "$OutDir\pico.manifest" -Force

$ZipPath = "dist\pico-windows-$Arch-$Profile.zip"
Compress-Archive -Path "$OutDir\*" -DestinationPath $ZipPath -Force
Write-Host "Packaged $ZipPath"
