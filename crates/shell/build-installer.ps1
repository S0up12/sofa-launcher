# Build sofa's setup: sofa-setup-<version>.exe, the styled app (crates/setup) that runs the
# NSIS setup.exe silently. For the NSIS setup: release agent + PIN-pad service and the driver setups go into
# src-tauri\installer\payload, then Tauri bundles them with the shell (NSIS).
# Usage (from anywhere): crates\shell\build-installer.ps1 [-NoSign]
# -NoSign: no latest.json (signing asks for the release key's password).
param([switch]$NoSign)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$payload = "$PSScriptRoot\src-tauri\installer\payload"

# Official releases, pinned by SHA-256 (BSD-3-Clause / MIT, redistributable).
$drivers = @(
    @{ File = 'ViGEmBus_1.22.0_x64_x86_arm64.exe'; Url = 'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe'; Sha256 = '89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A' },
    @{ File = 'HidHide_1.5.230_x64.exe'; Url = 'https://github.com/nefarius/HidHide/releases/download/v1.5.230.0/HidHide_1.5.230_x64.exe'; Sha256 = 'F4BBBCB82E6258641B887C74BC81C4C5F66E4AA811808DFC304347687B7605F6' }
)

cargo build --release -p sofa-agent -p sofa-logon --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'cargo build failed' }
New-Item -ItemType Directory -Force "$payload\drivers" | Out-Null
Copy-Item "$target\release\sofa-agent.exe", "$target\release\sofa-logon.exe" $payload

foreach ($d in $drivers) {
    $file = Join-Path "$payload\drivers" $d.File
    if (-not (Test-Path $file)) { Invoke-WebRequest $d.Url -OutFile $file }
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash
    if ($hash -ne $d.Sha256) {
        Remove-Item $file
        throw "$($d.File): SHA-256 $hash does not match the pinned $($d.Sha256)"
    }
}

Push-Location $PSScriptRoot
try {
    npx tauri build --bundles nsis --config src-tauri/tauri.installer.json
    if ($LASTEXITCODE) { throw 'tauri build failed' }
} finally { Pop-Location }
$version = (Get-Content "$PSScriptRoot\src-tauri\tauri.conf.json" -Raw | ConvertFrom-Json).version
$nsis = "$target\release\bundle\nsis\sofa_${version}_x64-setup.exe"

# The styled setup app (crates/setup) carries the NSIS installer and runs it silently.
$env:SOFA_SETUP_PAYLOAD = $nsis
Push-Location "$root\crates\setup"
try {
    & "$PSScriptRoot\node_modules\.bin\tauri.cmd" build --no-bundle
    if ($LASTEXITCODE) { throw 'setup build failed' }
} finally {
    Pop-Location
    Remove-Item Env:SOFA_SETUP_PAYLOAD
}
$setup = "$target\release\bundle\sofa-setup-$version.exe"
Copy-Item "$target\release\sofa-setup.exe" $setup
Get-Item $nsis, $setup | Select-Object FullName, Length

# The updater's manifest, when the release key is on this PC (release-sign.ps1 -NewKey).
if ($NoSign) {
    'Not signed (-NoSign).'
} elseif (Test-Path "$env:USERPROFILE\.sofa\release-key.pem") {
    & "$PSScriptRoot\release-sign.ps1" $setup
} else {
    'No release key: latest.json not written (release-sign.ps1 -NewKey makes one).'
}
