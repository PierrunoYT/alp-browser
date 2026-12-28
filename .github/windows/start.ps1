# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

# Runs job.ps1 on the desktop of the user. Its output goes to job.log, and its result to job.code.
param([string]$part)
$ErrorActionPreference = 'Stop'
Remove-Item "$env:USERPROFILE\job.*" -ErrorAction SilentlyContinue
New-Item "$env:USERPROFILE\job.log" | Out-Null
$command = "& C:\alp\.github\windows\job.ps1 $part *>&1 | ForEach-Object { `"`$_`" } | Out-File -Append -Encoding utf8 `$env:USERPROFILE\job.log; " +
  "Set-Content `$env:USERPROFILE\job.code `$LASTEXITCODE"
$encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
$action = New-ScheduledTaskAction powershell.exe "-ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand $encoded"
$user = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4
Register-ScheduledTask alp-job -Action $action -Principal $user -Settings $settings -Force | Out-Null
Start-ScheduledTask alp-job
