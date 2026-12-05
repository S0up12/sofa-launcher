# Sign a release for sofa's updater (crates/agent/src/update.rs).
#
#   release-sign.ps1 -NewKey          once: make the signing key (ECDSA P-256), stored
#                                     password-encrypted at -KeyPath, and print the public
#                                     key for PUBLIC_KEY in update.rs.
#   release-sign.ps1 <setup.exe>      write latest.json (version, setup name, SHA-256) and
#                                     latest.json.sig next to the setup. Upload all three
#                                     to the GitHub release.
#   -Version 1.0.1                    sign under another version (testing the updater with
#                                     SOFA_UPDATE_FROM only; releases use tauri.conf.json's).
#
# The key file and its password never go into the repo. Back both up: without them no
# installed sofa accepts an update again.
param(
    [string]$Setup,
    [switch]$NewKey,
    [string]$Version,
    [string]$KeyPath = "$env:USERPROFILE\.sofa\release-key.pem"
)
$ErrorActionPreference = 'Stop'
$curve = [Security.Cryptography.ECCurve+NamedCurves]::nistP256
$sha256 = [Security.Cryptography.HashAlgorithmName]::SHA256

function Read-Password([string]$Prompt) {
    $secure = Read-Host $Prompt -AsSecureString
    [Net.NetworkCredential]::new('', $secure).Password
}

if ($NewKey) {
    if (Test-Path $KeyPath) { throw "$KeyPath exists already; not overwriting a release key" }
    $pw = Read-Password 'New key password'
    if ($pw.Length -lt 12) { throw 'Use at least 12 characters' }
    if ($pw -ne (Read-Password 'Same password again')) { throw 'Passwords differ' }
    $ec = [Security.Cryptography.ECDsa]::Create($curve)
    $pbe = [Security.Cryptography.PbeParameters]::new(
        [Security.Cryptography.PbeEncryptionAlgorithm]::Aes256Cbc, $sha256, 600000)
    New-Item -ItemType Directory -Force (Split-Path $KeyPath) | Out-Null
    Set-Content -LiteralPath $KeyPath -Value $ec.ExportEncryptedPkcs8PrivateKeyPem([char[]]$pw, $pbe) -NoNewline
    $q = $ec.ExportParameters($false).Q
    "Key saved to $KeyPath"
    "PUBLIC_KEY for crates/agent/src/update.rs:"
    [Convert]::ToHexString($q.X + $q.Y).ToLower()
    return
}

if (-not $Setup) { throw 'Give the setup to sign, or -NewKey' }
$file = Get-Item -LiteralPath $Setup
$conf = (Get-Content "$PSScriptRoot\src-tauri\tauri.conf.json" -Raw | ConvertFrom-Json).version
# The agent compares against its Cargo version: a mismatch would offer the same update forever.
$cargo = [regex]::Match((Get-Content "$PSScriptRoot\..\..\Cargo.toml" -Raw), '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if ($conf -ne $cargo) { throw "tauri.conf.json says $conf, Cargo.toml says $cargo" }
$version = if ($Version) { $Version } else { $conf }
$hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLower()
# Compact JSON; the signature covers these exact bytes.
$json = [ordered]@{ version = $version; setup = $file.Name; sha256 = $hash } | ConvertTo-Json -Compress
$bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)

$ec = [Security.Cryptography.ECDsa]::Create()
$ec.ImportFromEncryptedPem((Get-Content -LiteralPath $KeyPath -Raw), [char[]](Read-Password "Password for $KeyPath"))
$sig = [Convert]::ToHexString($ec.SignData($bytes, $sha256)).ToLower()

$dir = $file.DirectoryName
[IO.File]::WriteAllBytes("$dir\latest.json", $bytes)
Set-Content -LiteralPath "$dir\latest.json.sig" -Value $sig -NoNewline
"Signed $($file.Name) ($version): $dir\latest.json, latest.json.sig"
