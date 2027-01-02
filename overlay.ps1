# Windows overlay run for PowerShell. GNU make is not included with Windows PowerShell.
# Keep Git in WSL if you like; run this from the Windows checkout.
#
# Window 1: .\overlay.ps1 dev
# Window 2: .\overlay.ps1 run
#
# Do not use npm run tauri dev for this debug overlay.

param(
    [Parameter(Position = 0)]
    [ValidateSet("dev", "run")]
    [string]$Target
)

$ErrorActionPreference = "Stop"
Set-Location -Path $PSScriptRoot

if (-not $Target) {
    Write-Host "Window 1: .\overlay.ps1 dev"
    Write-Host "Window 2: .\overlay.ps1 run"
    exit 1
}

if ($Target -eq "dev") {
    npm run dev
    exit $LASTEXITCODE
}

cargo build --manifest-path src-tauri/Cargo.toml
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

& .\src-tauri\target\debug\poe2-div-master.exe
exit $LASTEXITCODE
