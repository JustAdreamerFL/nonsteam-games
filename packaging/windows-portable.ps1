param(
  [Parameter(Mandatory=$true)][string]$AppDir,
  [Parameter(Mandatory=$true)][string]$OutZip
)
$ErrorActionPreference = "Stop"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("nsg-portable-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
  Copy-Item "$AppDir\*" $tmp -Recurse -Force
  Compress-Archive -Path "$tmp\*" -DestinationPath $OutZip -Force
  Write-Host "portable artifact: $OutZip (no launcher or updater)"
} finally {
  Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
