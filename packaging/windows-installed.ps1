param(
  [Parameter(Mandatory=$true)][string]$AppDir,
  [Parameter(Mandatory=$true)][string]$Version,
  [Parameter(Mandatory=$true)][string]$OutDir,
  [string]$Launcher = "$PSScriptRoot\..\target\release\launcher.exe",
  [string]$Updater = "$PSScriptRoot\..\target\release\updater.exe"
)
$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path "$OutDir\versions\$Version", "$OutDir\staging", "$OutDir\state" | Out-Null
Copy-Item "$AppDir\*" "$OutDir\versions\$Version" -Recurse -Force
Copy-Item $Launcher "$OutDir\launcher.exe" -Force
Copy-Item $Updater "$OutDir\updater.exe" -Force
Set-Content -NoNewline -Encoding ascii "$OutDir\current.txt" "$Version`n"
Write-Host "installed layout: $OutDir"
