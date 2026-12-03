#requires -Version 5.1
<#
.SYNOPSIS
    Builds the Taleeq kernel and UEFI Boot Wizard, then packages a bootable image.

.DESCRIPTION
    Produces:
      build/esp/EFI/BOOT/BOOTX64.EFI        UEFI Boot Wizard
      build/esp/EFI/TALEEQ/KERNEL.ELF       Taleeq x86_64 kernel
      build/taleeq-uefi.img                 64 MiB FAT32 ESP image
      build/taleeq.iso                      UEFI ISO9660 + El Torito image
#>

[CmdletBinding()]
param(
    [ValidateSet('Debug', 'Release')]
    [string]$Configuration = 'Release',
    [switch]$SkipImage,
    [switch]$SkipIso
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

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

Push-Location $root
try {
    $profileArgs = @()
    if ($Configuration -eq 'Release') {
        $profileArgs += '--release'
    }

    Write-Host "Building Taleeq kernel ($Configuration)..." -ForegroundColor Cyan
    cargo build --target x86_64-unknown-none @profileArgs -p taleeq-kernel
    if ($LASTEXITCODE -ne 0) {
        throw 'Kernel build failed.'
    }

    Write-Host "Building Taleeq UEFI Boot Wizard ($Configuration)..." -ForegroundColor Cyan
    cargo build --target x86_64-unknown-uefi @profileArgs -p taleeq-uefi-bootloader
    if ($LASTEXITCODE -ne 0) {
        throw 'UEFI bootloader build failed.'
    }

    $profileDir = if ($Configuration -eq 'Release') { 'release' } else { 'debug' }
    $kernel = Join-Path $root "target\x86_64-unknown-none\$profileDir\taleeq-kernel"
    $bootloader = Join-Path $root "target\x86_64-unknown-uefi\$profileDir\taleeq-uefi-bootloader.efi"
    if (-not (Test-Path $kernel)) {
        throw "Kernel binary not found: $kernel"
    }
    if (-not (Test-Path $bootloader)) {
        throw "Bootloader binary not found: $bootloader"
    }

    $esp = Join-Path $root 'build\esp'
    $efiBoot = Join-Path $esp 'EFI\BOOT'
    $efiTaleeq = Join-Path $esp 'EFI\TALEEQ'
    New-Item -ItemType Directory -Force -Path $efiBoot, $efiTaleeq | Out-Null

    Copy-Item $bootloader (Join-Path $efiBoot 'BOOTX64.EFI') -Force
    Copy-Item $kernel (Join-Path $efiTaleeq 'KERNEL.ELF') -Force

    Write-Host 'ESP layout:' -ForegroundColor Cyan
    Get-ChildItem $esp -Recurse -File |
        Select-Object @{Name = 'Path'; Expression = { $_.FullName.Substring($esp.Length + 1) } }, Length |
        Format-Table -AutoSize

    if (-not $SkipImage) {
        $image = Join-Path $root 'build\taleeq-uefi.img'
        Write-Host 'Creating FAT32 UEFI image...' -ForegroundColor Cyan
        python (Join-Path $root 'tools\mkimage\mkimage.py') --esp $esp --out $image --size-mb 64
        if ($LASTEXITCODE -ne 0) {
            throw 'Image creation failed.'
        }
    }

    if (-not $SkipIso) {
        $iso = Join-Path $root 'build\taleeq.iso'
        Write-Host 'Creating UEFI El Torito ISO...' -ForegroundColor Cyan
        python (Join-Path $root 'tools\mkiso\mkiso.py') --esp $esp --out $iso
        if ($LASTEXITCODE -ne 0) {
            throw 'ISO creation failed.'
        }
        Write-Host 'ISO is UEFI-only; the legacy BIOS path arrives in Phase 3.' -ForegroundColor DarkGray
    }

    Write-Host ''
    Write-Host 'Build complete.' -ForegroundColor Green
    Write-Host 'Run: ./scripts/run-qemu.ps1        (FAT32 disk image)'
    Write-Host 'Run: ./scripts/run-qemu.ps1 -Iso   (UEFI ISO)'
}
finally {
    Pop-Location
}
