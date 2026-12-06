param(
  [Parameter(Mandatory=$true)][string[]]$Files,
  [string]$WorkDir = 'C:\runner',
  [string]$Subject = 'CN=nonsteam games self-signed'
)

$ErrorActionPreference = 'Stop'
$store = 'Cert:\LocalMachine\My'
$certDir = Join-Path $WorkDir 'codesign'
New-Item -ItemType Directory -Force -Path $certDir | Out-Null
$pfx = Join-Path $certDir 'nonsteam-games-selfsigned.pfx'
$cer = Join-Path $certDir 'nonsteam-games-selfsigned.cer'
$passwordFile = Join-Path $certDir 'password.txt'

if (!(Test-Path $pfx)) {
  if (!(Test-Path $passwordFile)) {
    $alphabet = 'abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789'
    $chars = 1..32 | ForEach-Object { $alphabet[(Get-Random -Maximum $alphabet.Length)] }
    Set-Content -NoNewline -Path $passwordFile -Value ($chars -join '')
  }
  $password = (Get-Content -Raw $passwordFile).Trim()
  $secure = ConvertTo-SecureString -String $password -Force -AsPlainText
  $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $Subject `
    -KeyExportPolicy Exportable -KeyUsage DigitalSignature `
    -CertStoreLocation $store -HashAlgorithm SHA256 `
    -NotAfter (Get-Date).AddYears(5)
  Export-PfxCertificate -Cert $cert -FilePath $pfx -Password $secure | Out-Null
  Export-Certificate -Cert $cert -FilePath $cer | Out-Null
}

$password = (Get-Content -Raw $passwordFile).Trim()
$secure = ConvertTo-SecureString -String $password -Force -AsPlainText
$imported = Import-PfxCertificate -FilePath $pfx -CertStoreLocation $store -Password $secure
$cert = $imported | Where-Object { $_.HasPrivateKey } | Select-Object -First 1
if ($null -eq $cert) {
  $cert = Get-ChildItem $store |
    Where-Object { $_.Subject -eq $Subject -and $_.HasPrivateKey } |
    Sort-Object NotAfter -Descending | Select-Object -First 1
}
if ($null -eq $cert) { throw 'code-signing certificate not found' }

foreach ($file in $Files) {
  if (!(Test-Path $file)) { throw "missing file to sign: $file" }
  Write-Host "Signing $file"
  $signature = Set-AuthenticodeSignature -FilePath $file -Certificate $cert `
    -HashAlgorithm SHA256 -TimestampServer 'http://timestamp.digicert.com'
  if ($signature.Status -ne 'Valid') {
    $signature = Set-AuthenticodeSignature -FilePath $file -Certificate $cert -HashAlgorithm SHA256
  }
  $check = Get-AuthenticodeSignature -FilePath $file
  Write-Host ("  status: {0}" -f $check.Status)
}
Write-Host "Certificate: $cer"
Write-Host "PFX: $pfx"
