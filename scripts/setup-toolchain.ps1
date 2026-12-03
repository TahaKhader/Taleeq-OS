#requires -Version 5.1
<#
.SYNOPSIS
    Installs and verifies the Taleeq OS Phase 2 toolchain on Windows.

.DESCRIPTION
    Installs Rust (rustup), NASM and QEMU through winget when missing, adds the
    x86_64 UEFI/bare-metal Rust targets, installs the Python asset tools, and
    reports the OVMF firmware shipped with QEMU.
#>

$ErrorActionPreference = 'Stop'

function Test-Command {
    param([Parameter(Mandatory)][string]$Name)
    return [bool](Get-Command $Name -ErrorAction SilentlyContinue)
}

function Add-ToolchainPaths {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path $cargoBin) {
        $env:Path = "$cargoBin;$env:Path"
    }
    foreach ($nasm in @(
        (Join-Path $env:LOCALAPPDATA 'bin\NASM'),
        (Join-Path $env:ProgramFiles 'NASM'),
        (Join-Path ${env:ProgramFiles(x86)} 'NASM')
    )) {
        if ($nasm -and (Test-Path $nasm)) {
            $env:Path = "$nasm;$env:Path"
            break
        }
    }
    $qemuDir = Join-Path $env:ProgramFiles 'qemu'
    if (Test-Path (Join-Path $qemuDir 'qemu-system-x86_64.exe')) {
        $env:Path = "$qemuDir;$env:Path"
    }
}

function Install-WingetPackage {
    param(
        [Parameter(Mandatory)][string]$Id,
        [Parameter(Mandatory)][string]$DisplayName
    )
    if (-not (Test-Command 'winget')) {
        throw "winget is required to install $DisplayName automatically."
    }
    Write-Host "Installing $DisplayName ($Id)..." -ForegroundColor Cyan
    winget install --id $Id --exact --silent `
        --accept-package-agreements --accept-source-agreements --disable-interactivity
    if ($LASTEXITCODE -ne 0) {
        throw "winget failed to install $DisplayName (exit $LASTEXITCODE)."
    }
    Add-ToolchainPaths
}

Add-ToolchainPaths

if (-not (Test-Command 'rustup')) {
    Install-WingetPackage -Id 'Rustlang.Rustup' -DisplayName 'Rustup'
}
if (-not (Test-Command 'nasm')) {
    Install-WingetPackage -Id 'NASM.NASM' -DisplayName 'NASM'
}
if (-not (Test-Command 'qemu-system-x86_64')) {
    Install-WingetPackage -Id 'SoftwareFreedomConservancy.QEMU' -DisplayName 'QEMU'
}

Write-Host 'Installing Rust targets...' -ForegroundColor Cyan
rustup target add x86_64-unknown-uefi x86_64-unknown-none
if ($LASTEXITCODE -ne 0) {
    throw 'rustup target add failed.'
}

Write-Host 'Installing Python asset dependencies...' -ForegroundColor Cyan
python -m pip install --user --quiet pillow arabic-reshaper python-bidi
if ($LASTEXITCODE -ne 0) {
    throw 'Python dependency installation failed.'
}

Add-ToolchainPaths
$qemuPath = $null
$qemu = Get-Command qemu-system-x86_64 -ErrorAction SilentlyContinue
if ($qemu) {
    $qemuPath = $qemu.Source
} else {
    $fallback = Join-Path $env:ProgramFiles 'qemu\qemu-system-x86_64.exe'
    if (Test-Path $fallback) {
        $qemuPath = $fallback
    }
}
if ($qemuPath) {
    $qemuShare = Join-Path (Split-Path $qemuPath) 'share'
    $ovmf = Join-Path $qemuShare 'edk2-x86_64-code.fd'
} else {
    $ovmf = $null
}

Write-Host ''
Write-Host 'Taleeq Phase 2 toolchain' -ForegroundColor Green
Write-Host "  rustc : $((rustc --version) -join '')"
Write-Host "  cargo : $((cargo --version) -join '')"
Write-Host "  nasm  : $((nasm -v) -join '')"
Write-Host "  qemu  : $qemuPath"
if ($ovmf -and (Test-Path $ovmf)) {
    Write-Host "  OVMF  : $ovmf"
} else {
    Write-Warning 'OVMF/EDK2 x86_64 firmware was not found next to QEMU.'
}
Write-Host ''
Write-Host 'Next: ./scripts/build.ps1 then ./scripts/run-qemu.ps1'
