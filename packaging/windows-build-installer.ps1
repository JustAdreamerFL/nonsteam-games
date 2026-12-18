param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$StagingDir,
  [Parameter(Mandatory = $true)][string]$OutDir,
  [string]$Iscc = '',
  [switch]$Sign
)

$ErrorActionPreference = 'Stop'
$scriptRoot = Split-Path -Parent $MyInvocation.MyCommand.Path

$StagingDir = (Resolve-Path $StagingDir).Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$outDir = (Resolve-Path $OutDir).Path
$IconFile = (Resolve-Path (Join-Path $scriptRoot '..\crates\app\icons\nonsteam-games-installer.ico')).Path

if (-not (Test-Path (Join-Path $StagingDir "versions\$Version\nonsteam-games.exe"))) {
  throw "staging tree has no versions\$Version\nonsteam-games.exe: $StagingDir"
}

if (-not $Iscc) {
  $candidates = @(
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 7\ISCC.exe')
  )
  $Iscc = $candidates | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
}
if (-not $Iscc -or -not (Test-Path $Iscc)) {
  throw 'ISCC.exe not found. Install Inno Setup 6/7 or pass -Iscc.'
}

$iss = Join-Path $scriptRoot 'windows-installer.iss'
& $Iscc "/DMyAppVersion=$Version" `
  "/DStagingDir=$StagingDir" `
  "/DInstallerOutputDir=$OutDir" `
  "/DIconFile=$IconFile" `
  $iss
if ($LASTEXITCODE -ne 0) { throw "ISCC failed with $LASTEXITCODE" }

$installer = Join-Path $OutDir "NonSteamGames-$Version-win64-x86_64-installable.exe"
if (-not (Test-Path $installer)) {
  throw "ISCC did not produce $installer"
}

if ($Sign) {
  $signScript = Join-Path $scriptRoot 'windows-sign.ps1'
  if (Test-Path $signScript) {
    & $signScript -Files @($installer) -WorkDir $OutDir
  }
}

Write-Output $installer
