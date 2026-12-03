#requires -Version 5.1
<#
.SYNOPSIS
    Boots Taleeq OS in QEMU with the EDK2/OVMF UEFI firmware.

.PARAMETER Headless
    Run without a window and expose the QEMU monitor on -MonitorPort.

.PARAMETER MonitorPort
    TCP port for the headless QEMU monitor (default 45454).

.PARAMETER Image
    Raw disk image to boot (default build/taleeq-uefi.img).

.PARAMETER Iso
    Boot the UEFI El Torito ISO at build/taleeq.iso instead of the disk image.

.EXAMPLE
    ./scripts/run-qemu.ps1
    ./scripts/run-qemu.ps1 -Iso
    ./scripts/run-qemu.ps1 -Headless -MonitorPort 45454
#>

[CmdletBinding()]
param(
    [int]$MemoryMb = 512,
    [int]$CpuCount = 2,
    [switch]$Headless,
    [switch]$Iso,
    [int]$MonitorPort = 45454,
    [string]$Image
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$qemuPath = $null
$qemuCommand = Get-Command qemu-system-x86_64 -ErrorAction SilentlyContinue
if ($qemuCommand) {
    $qemuPath = $qemuCommand.Source
} else {
    $fallback = Join-Path $env:ProgramFiles 'qemu\qemu-system-x86_64.exe'
    if (Test-Path $fallback) {
        $qemuPath = $fallback
    }
}
if (-not $qemuPath) {
    throw 'qemu-system-x86_64 was not found. Run ./scripts/setup-toolchain.ps1 first.'
}

$qemuShare = Join-Path (Split-Path $qemuPath) 'share'
$firmware = Join-Path $qemuShare 'edk2-x86_64-code.fd'
if (-not (Test-Path $firmware)) {
    throw "OVMF/EDK2 x86_64 firmware not found: $firmware"
}

$varsTemplate = Join-Path $qemuShare 'edk2-x86_64-vars.fd'
if (-not (Test-Path $varsTemplate)) {
    $varsTemplate = Join-Path $qemuShare 'edk2-i386-vars.fd'
}
if (-not (Test-Path $varsTemplate)) {
    throw "OVMF/EDK2 NVRAM template not found in $qemuShare"
}

if ($Iso) {
    if (-not $Image) {
        $Image = Join-Path $root 'build\taleeq.iso'
    }
    if (-not (Test-Path $Image)) {
        throw "ISO not found: $Image. Run ./scripts/build.ps1 first."
    }
    $mediaArguments = @('-cdrom', $Image, '-boot', 'order=d')
} else {
    if (-not $Image) {
        $Image = Join-Path $root 'build\taleeq-uefi.img'
    }
    if (-not (Test-Path $Image)) {
        throw "Boot image not found: $Image. Run ./scripts/build.ps1 first."
    }
    $mediaArguments = @(
        '-drive', "format=raw,file=$Image,if=ide,index=0,media=disk"
    )
}

$runDir = Join-Path $root 'build\qemu'
New-Item -ItemType Directory -Force -Path $runDir | Out-Null
$vars = Join-Path $runDir 'OVMF_VARS.fd'
Copy-Item $varsTemplate $vars -Force

$arguments = @(
    '-machine', 'q35',
    '-m', "$MemoryMb",
    '-smp', "$CpuCount",
    '-drive', "if=pflash,format=raw,readonly=on,file=$firmware",
    '-drive', "if=pflash,format=raw,file=$vars",
    '-vga', 'std',
    '-no-reboot'
) + $mediaArguments

if ($Headless) {
    $arguments += @('-display', 'none', '-monitor', "telnet:127.0.0.1:$MonitorPort,server,nowait")
}

Write-Host "Booting $Image with OVMF..." -ForegroundColor Cyan
& $qemuPath @arguments
exit $LASTEXITCODE
