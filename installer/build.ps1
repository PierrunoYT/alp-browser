# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.
#
# Builds target\installer\Alp-Setup.exe. Needs Rust and Inno Setup 6.3 or later.

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is missing. Install it with: winget install JRSoftware.InnoSetup' }

# A separate target folder, so that a running target\release\alp.exe does not block the build.
$output = Join-Path (Get-Location) 'target\installer'
# The installer is for x64, whatever this PC or its Cargo settings use.
$messages = cargo build --release --locked --target x86_64-pc-windows-msvc --target-dir $output --message-format=json-render-diagnostics
if ($LASTEXITCODE) { throw 'The build failed.' }
$messages = $messages | ConvertFrom-Json

$exe = ($messages | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'alp' }).executable
$package = ($messages | Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'alp' }).package_id
$icon = Join-Path ($messages | Where-Object { $_.reason -eq 'build-script-executed' -and $_.package_id -eq $package }).out_dir 'alp.ico'
$version = ((cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages | Where-Object id -eq $package).version

& $iscc /Qp "/DVersion=$version" "/DExe=$exe" "/DIcon=$icon" "/O$output" installer\alp.iss
if ($LASTEXITCODE) { throw 'Inno Setup failed.' }
Get-Item "$output\Alp-Setup.exe"
