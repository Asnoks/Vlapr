# Vlapr Hardened Release + Inno Setup 7 Installer Builder
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = "D:\rust\rustup"
$env:CARGO_HOME  = "D:\rust\cargo"
$env:PATH        = "D:\rust\cargo\bin;$env:PATH"

# Strip local machine paths & enable Windows DEP/ASLR/High-Entropy-VA exploit mitigations
$env:RUSTFLAGS = @(
    "--remap-path-prefix=D:\rust\cargo\registry\src=/src"
    "--remap-path-prefix=D:\rust\rustup=/rust"
    "--remap-path-prefix=$root=/app"
    "-C link-arg=-Wl,--nxcompat"
    "-C link-arg=-Wl,--dynamicbase"
    "-C link-arg=-Wl,--high-entropy-va"
) -join ' '

Write-Host "[1/4] Building hardened Vlapr release binary (LTO fat, stripped, DEP/ASLR)..." -ForegroundColor Cyan
Set-Location $root
cargo build --release --message-format=short
if ($LASTEXITCODE -ne 0) { throw "Cargo build failed" }

Write-Host "[2/4] Deploying vlapr.exe..." -ForegroundColor Cyan
Get-Process vlapr -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300
Copy-Item "$root\target\release\vlapr.exe" "$root\vlapr.exe" -Force

Write-Host "[3/4] Compiling Inno Setup 7 installer..." -ForegroundColor Cyan
$iscc = "C:\Program Files\Inno Setup 7\ISCC.exe"
if (-not (Test-Path $iscc)) { throw "Inno Setup 7 compiler not found at $iscc" }
& $iscc "$PSScriptRoot\vlapr_setup.iss"
if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }

Write-Host "[4/4] Generating SHA-256 integrity checksums..." -ForegroundColor Cyan
$setupExe = "$root\release\Vlapr-Setup-1.0.0.exe"
$hSetup = (Get-FileHash $setupExe -Algorithm SHA256).Hash
$hApp   = (Get-FileHash "$root\vlapr.exe" -Algorithm SHA256).Hash
@(
    "# Vlapr 1.0.0 SHA-256 Checksums"
    "$hSetup  Vlapr-Setup-1.0.0.exe"
    "$hApp  vlapr.exe"
) | Set-Content "$root\release\SHA256SUMS.txt" -Encoding UTF8

$mb = [math]::Round((Get-Item $setupExe).Length / 1MB, 2)
Write-Host "BUILD_INSTALLER_OK: $setupExe ($mb MB)" -ForegroundColor Green
