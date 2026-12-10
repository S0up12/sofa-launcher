# Stop sofa, build the optimised shell + agent, start the agent again (it starts the shell next to it).
# Usage (from anywhere): crates\shell\dev-restart.ps1 [-NoStart] [agent args, e.g. --open]
param([switch]$NoStart, [Parameter(ValueFromRemainingArguments)][string[]]$AgentArgs)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\..\.."
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root\target" }
$release = "$target\release"

$procs = Get-Process sofa-agent, sofa-shell -ErrorAction SilentlyContinue
$procs | Stop-Process -Force
$procs | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue

# ponytail: a still-locked exe can be renamed but not overwritten; move it aside so the build can write.
foreach ($name in 'sofa-agent', 'sofa-shell') {
    $exe = "$release\$name.exe"
    if (-not (Test-Path $exe)) { continue }
    try { [IO.File]::Open($exe, 'Open', 'ReadWrite', 'None').Dispose() }
    catch { Move-Item $exe "$exe.old-$(Get-Date -Format yyyyMMddHHmmss)" -Force }
}

Push-Location $PSScriptRoot
try {
    npx tauri build --no-bundle
    if ($LASTEXITCODE) { throw 'shell build failed' }
} finally { Pop-Location }

cargo build --release -p sofa-agent --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'agent build failed' }

if ($NoStart) { return }
if ($AgentArgs) { Start-Process "$release\sofa-agent.exe" -ArgumentList $AgentArgs }
else { Start-Process "$release\sofa-agent.exe" }
