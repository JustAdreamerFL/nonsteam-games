#
# Build the per-user Windows MSI for nonsteam games from a staged install tree.
#
# Usage:
#   ./packaging/build-windows-msi.ps1 -Version 0.3.0 `
#       -StagingDir dist/win-installable -OutDir dist [-WiXDir C:\wix314] [-Sign]
#
# The staging directory is the same tree packaging/windows-build.sh produces
# (launcher.exe, updater.exe, current.txt, update.json, versions\<version>\...).
# WiX Toolset 3.14 is used because it runs on .NET Framework alone; when it is
# not supplied the portable binaries are downloaded from the official release.
#
param(
  [Parameter(Mandatory = $true)][string]$Version,
  [Parameter(Mandatory = $true)][string]$StagingDir,
  [Parameter(Mandatory = $true)][string]$OutDir,
  [string]$WiXDir = '',
  [string]$WorkDir = '',
  [switch]$Sign
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
  throw "Version must be numeric x.y.z for MSI ProductVersion, got '$Version'"
}

$scriptRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$msiDir = Join-Path $scriptRoot 'msi'
$repoRoot = Split-Path -Parent $scriptRoot

if (-not (Test-Path (Join-Path $StagingDir 'launcher.exe'))) {
  throw "staging directory has no launcher.exe: $StagingDir"
}
if (-not (Test-Path (Join-Path $StagingDir "versions\$Version"))) {
  throw "staging directory has no versions\${Version}: $StagingDir"
}

# --- WiX toolset -----------------------------------------------------------
function Resolve-Wix {
  param([string]$Requested)
  if ($Requested) {
    $candle = Join-Path $Requested 'candle.exe'
    if (-not (Test-Path $candle)) { throw "candle.exe not found in $Requested" }
    return $Requested
  }
  $onPath = Get-Command candle.exe -ErrorAction SilentlyContinue
  if ($onPath) { return (Split-Path -Parent $onPath.Source) }

  $cacheRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
  $target = Join-Path $cacheRoot 'wix314'
  if (Test-Path (Join-Path $target 'candle.exe')) { return $target }

  $zip = Join-Path $cacheRoot 'wix314-binaries.zip'
  $url = 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip'
  Write-Host "downloading WiX Toolset 3.14 from $url"
  [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
  Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
  New-Item -ItemType Directory -Force -Path $target | Out-Null
  Expand-Archive -Path $zip -DestinationPath $target -Force
  if (-not (Test-Path (Join-Path $target 'candle.exe'))) {
    throw "WiX archive extracted without candle.exe in $target"
  }
  return $target
}

function Resolve-Localization {
  param([string]$WixRoot, [string]$Work)
  $shipped = Join-Path $WixRoot 'WixUI_en-us.wxl'
  if (Test-Path $shipped) { return $shipped }
  $cacheDir = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { $env:TEMP }
  $cached = Join-Path $cacheDir 'wix314\WixUI_en-us.wxl'
  if (Test-Path $cached) { return $cached }
  # The binaries archive ships the UI extension without its localization, so
  # take the matching file from the same tag.
  $url = 'https://raw.githubusercontent.com/wixtoolset/wix3/wix3141rtm/src/ext/UIExtension/wixlib/WixUI_en-us.wxl'
  Write-Host "downloading WiX UI localization from $url"
  try {
    Invoke-WebRequest -Uri $url -OutFile $cached -UseBasicParsing
    return $cached
  } catch {
    $fallback = Join-Path $Work 'WixUI_en-us.wxl'
    Invoke-WebRequest -Uri $url -OutFile $fallback -UseBasicParsing
    return $fallback
  }
}

function Find-Python {
  if (Get-Command python -ErrorAction SilentlyContinue) {
    return @{ Exe = 'python'; Prefix = @() }
  }
  if (Get-Command py -ErrorAction SilentlyContinue) {
    return @{ Exe = 'py'; Prefix = @('-3') }
  }
  throw 'python 3 is required to generate the WiX payload fragment'
}

$wix = Resolve-Wix -Requested $WiXDir
$python = Find-Python

if (-not $WorkDir) {
  $WorkDir = Join-Path ([IO.Path]::GetTempPath()) "nonsteam-msi-$Version"
}
if (Test-Path $WorkDir) { Remove-Item -Recurse -Force $WorkDir }
New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# --- inputs ----------------------------------------------------------------
$payload = Join-Path $WorkDir 'payload.wxs'
$license = Join-Path $WorkDir 'license.rtf'
$locFile = Resolve-Localization -WixRoot $wix -Work $WorkDir
$pyPrefix = $python.Prefix

& $python.Exe @pyPrefix (Join-Path $msiDir 'gen-fragment.py') `
  --staging $StagingDir --version $Version --out $payload
if ($LASTEXITCODE -ne 0) { throw 'payload fragment generation failed' }

& $python.Exe @pyPrefix (Join-Path $msiDir 'make-license-rtf.py') `
  (Join-Path $repoRoot 'LICENSE') $license
if ($LASTEXITCODE -ne 0) { throw 'licence RTF generation failed' }

# --- compile and link ------------------------------------------------------
$candle = Join-Path $wix 'candle.exe'
$light = Join-Path $wix 'light.exe'

& $candle -nologo -arch x64 -ext WixUtilExtension `
  "-dProductVersion=$Version" "-dLicenseRtf=$license" `
  -out "$WorkDir\" `
  (Join-Path $msiDir 'product.wxs') $payload
if ($LASTEXITCODE -ne 0) { throw "candle failed with $LASTEXITCODE" }

$msi = Join-Path (Resolve-Path $OutDir) "NonSteamGames-$Version-win64.msi"
# ICE30 false positives: WiX de-shortens the MSI short-name table for the GTK
# runtime (thousands of files under deep share/icons paths) and then reports
# files from different directories as clashing. gen-fragment.py emits exactly
# one component per install path, and the install is verified file by file on
# Windows after packaging.
& $light -nologo -ext WixUIExtension -ext WixUtilExtension `
  -cultures:en-us -loc $locFile `
  -sice:ICE30 `
  -b $StagingDir `
  -out $msi `
  (Join-Path $WorkDir 'product.wixobj') (Join-Path $WorkDir 'payload.wixobj')
if ($LASTEXITCODE -ne 0) { throw "light failed with $LASTEXITCODE" }

if ($Sign) {
  $signScript = Join-Path $scriptRoot 'sign-windows.ps1'
  if (Test-Path $signScript) { & $signScript -Files @($msi) }
}

$size = [math]::Round((Get-Item $msi).Length / 1MB, 1)
Write-Host "MSI: $msi ($size MB)"
Write-Output $msi
