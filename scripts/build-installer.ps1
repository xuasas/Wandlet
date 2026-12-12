$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host "[1/3] Building main app (release)..."
    cargo build --release
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "[2/3] Building installer (release)..."
    Push-Location (Join-Path $root "installer")
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }

    Write-Host "[3/3] Packaging dist/Wandlet-Setup.exe..."
    $dist = Join-Path $root "dist"
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $out = Join-Path $dist "Wandlet-Setup.exe"
    Copy-Item (Join-Path $root "installer\target\release\wandlet-setup.exe") $out -Force
    $sizeMb = [math]::Round((Get-Item $out).Length / 1MB, 2)
    Write-Host "Done: $out ($sizeMb MB)"
} finally {
    Pop-Location
}
