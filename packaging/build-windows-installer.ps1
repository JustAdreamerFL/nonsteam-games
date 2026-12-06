param(
  [Parameter(Mandatory=$true)][string]$Version,
  [Parameter(Mandatory=$true)][string]$StagingDir,
  [Parameter(Mandatory=$true)][string]$OutDir,
  [string]$WorkDir = 'C:\runner',
  [string]$Iscc = 'C:\Program Files\Inno Setup 7\ISCC.exe'
)

$ErrorActionPreference = 'Stop'
$app = Join-Path $StagingDir "versions\$Version\nonsteam-games.exe"
$files = @(
  (Join-Path $StagingDir 'launcher.exe'),
  (Join-Path $StagingDir 'updater.exe'),
  $app,
  (Join-Path (Split-Path $StagingDir -Parent) 'win-portable\nonsteam-games.exe')
) | Where-Object { Test-Path $_ }

& (Join-Path $WorkDir 'sign-windows.ps1') -Files $files

& $Iscc "/DMyAppVersion=$Version" `
  "/DStagingDir=$StagingDir" `
  "/DInstallerOutputDir=$OutDir" `
  (Join-Path $WorkDir 'windows-installer.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with $LASTEXITCODE" }

$installer = Join-Path $OutDir "NonSteamGames-$Version-win64-installable.exe"
& (Join-Path $WorkDir 'sign-windows.ps1') -Files @($installer)
Write-Output $installer
