<#
Builds SlicerCam from source on Windows.

  scripts\build.ps1               build target\release\slicercam.exe
  scripts\build.ps1 -Run          build, then start it
  scripts\build.ps1 -Installer    also make the -setup.exe and .msi in target\packages

Needs Rust (https://rustup.rs) and the Visual Studio C++ build tools that rustup's installer offers.
The right Rust version is picked up from rust-toolchain.toml. The first build compiles 600+ crates and
takes a while; later builds take under a minute.

Kept to plain ASCII: Windows PowerShell 5.1 reads scripts without a byte order mark as ANSI.
#>
param([switch]$Installer, [switch]$Run)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

# cargo: on the PATH, or where rustup puts it
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path (Join-Path $cargoBin 'cargo.exe')) {
        $env:Path = "$cargoBin;$env:Path"
    } else {
        Write-Host 'Rust is not installed. Get it from https://rustup.rs (accept the Visual Studio C++ build tools it offers), then run this again.' -ForegroundColor Yellow
        exit 1
    }
}

Write-Host 'Building SlicerCam (release)...' -ForegroundColor Cyan
cargo build --release
if ($LASTEXITCODE -ne 0) {
    Write-Host 'The build failed. If the error mentions link.exe, install the Visual Studio C++ build tools (Desktop development with C++).' -ForegroundColor Red
    exit $LASTEXITCODE
}
$exe = Join-Path (Get-Location) 'target\release\slicercam.exe'
Write-Host "Built $exe" -ForegroundColor Green

if ($Installer) {
    # The installers bundle ffmpeg for the network camera. scripts/build-ffmpeg.sh builds it on Linux
    # (or WSL): bash scripts/build-ffmpeg.sh x86_64-pc-windows-msvc
    $ffmpeg = 'binaries\ffmpeg-x86_64-pc-windows-msvc.exe'
    if (-not (Test-Path $ffmpeg)) {
        Write-Host "The installers bundle ffmpeg, and $ffmpeg is missing." -ForegroundColor Yellow
        Write-Host 'Build it in WSL or on Linux with: bash scripts/build-ffmpeg.sh x86_64-pc-windows-msvc' -ForegroundColor Yellow
        Write-Host 'or copy any ffmpeg.exe there under that name, then run this again.' -ForegroundColor Yellow
        exit 1
    }
    if (-not (Get-Command cargo-packager -ErrorAction SilentlyContinue)) {
        Write-Host 'Installing cargo-packager...' -ForegroundColor Cyan
        cargo install cargo-packager --version 0.11.8 --locked
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    Write-Host 'Making the installers...' -ForegroundColor Cyan
    cargo packager --release --formats nsis,wix
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host 'Installers are in target\packages' -ForegroundColor Green
}

if ($Run) {
    Start-Process $exe
}
