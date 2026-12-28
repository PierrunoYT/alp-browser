# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

# A part of CI on Windows, on its desktop: job.ps1 check|package|app
param([string]$part)
$ProgressPreference = 'SilentlyContinue'
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ";$env:USERPROFILE\.cargo\bin"
$env:PYTHONIOENCODING = 'utf-8'
$root = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $root

# Programs write to stderr without an error, but their exit code counts.
function Invoke-Step([string]$program, [string[]]$options) {
  "> $program $options"
  $ErrorActionPreference = 'Continue'
  & $program @options 2>&1 | ForEach-Object { "$_" }
  if ($LASTEXITCODE) { throw "$program ended with $LASTEXITCODE." }
}
function Install([string[]]$options = @()) {
  $setup = Start-Process $installer (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $options) -PassThru
  if (-not $setup.WaitForExit(300000)) { throw 'The installer did not finish.' }
  if ($setup.ExitCode) { throw "The installer failed with $($setup.ExitCode)." }
}

function Test-Installer {
  $app = "$env:LOCALAPPDATA\Programs\Alp"
  $profileDir = "$env:LOCALAPPDATA\Alp"
  Install
  foreach ($file in 'alp.exe', 'LICENSE.txt', 'LICENSE-EXCEPTION.md', 'THIRD-PARTY-LICENSES.txt') {
    if (-not (Test-Path "$app\$file")) { throw "$file is missing." }
  }
  # An error message also keeps Alp running, but only a working page runs this script.
  $page = New-Item -ItemType Directory "$env:TEMP\page"
  Set-Content "$page\index.html" "<script>fetch('loaded' + location.search)</script>"
  $requests = "$env:TEMP\requests.log"
  $server = Start-Process python '-m', 'http.server', '8000', '--bind', '127.0.0.1', '--directory', $page -RedirectStandardError $requests -WindowStyle Hidden -PassThru
  Start-Sleep 3
  $alp = Start-Process "$app\alp.exe" 'http://127.0.0.1:8000' -PassThru
  for ($i = 0; -not (Select-String 'GET /loaded' $requests -Quiet) -and $i -lt 60; $i++) { Start-Sleep 1 }
  Get-Content $requests
  if (-not (Select-String 'GET /loaded' $requests -Quiet)) { throw 'The page did not load.' }

  # Alp loads nothing if WebView2 does not make the tab private.
  $private = Start-Process "$app\alp.exe" '--private', 'http://127.0.0.1:8000/?private' -PassThru
  for ($i = 0; -not (Select-String 'GET /loaded\?private' $requests -Quiet) -and $i -lt 60; $i++) { Start-Sleep 1 }
  if (-not (Select-String 'GET /loaded\?private' $requests -Quiet)) { throw 'The page did not load in a private window.' }
  Start-Sleep 2
  $private.CloseMainWindow() | Out-Null
  if (-not $private.WaitForExit(10000)) { throw 'The private window did not close.' }
  if (-not (Select-String '127.0.0.1:8000' "$profileDir\history.jsonl" -SimpleMatch -Quiet)) { throw 'The history is missing.' }
  if (Select-String '?private' "$profileDir\*.json*" -SimpleMatch -Quiet) { throw 'Alp remembers the private window.' }
  Stop-Process $server
  if ($alp.HasExited) { throw "Alp exited with $($alp.ExitCode)." }

  Install
  if (-not $alp.WaitForExit(10000)) { throw 'The update did not close Alp.' }
  if (Get-Process alp -ErrorAction SilentlyContinue) { throw 'The installer started Alp without being asked.' }

  # Alp updates itself like this.
  Install '/RELAUNCH'
  for ($i = 0; -not ($alp = Get-Process alp -ErrorAction SilentlyContinue) -and $i -lt 20; $i++) { Start-Sleep 1 }
  if (-not $alp) { throw 'Alp did not start again after the update.' }
  Start-Sleep 5
  $alp.CloseMainWindow() | Out-Null
  if (-not $alp.WaitForExit(10000)) { throw 'Alp did not close.' }

  $setup = Start-Process $installer '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/DIR=$profileDir" -PassThru
  if (-not $setup.WaitForExit(300000)) { throw 'The installer did not finish.' }
  if (-not $setup.ExitCode -or (Test-Path "$profileDir\alp.exe")) { throw 'Alp was installed into the browser profile.' }

  $alp = Start-Process "$app\alp.exe" -PassThru
  Start-Sleep 5
  Start-Process "$app\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
  Start-Sleep 10
  if ($alp.HasExited -or -not (Test-Path "$app\unins000.exe")) { throw 'Uninstalling did not wait for Alp to close.' }
  $alp.CloseMainWindow() | Out-Null
  if (-not $alp.WaitForExit(10000)) { throw 'Alp did not close.' }

  Start-Process "$app\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
  for ($i = 0; (Test-Path $app) -and $i -lt 60; $i++) { Start-Sleep 1 }
  if (Test-Path $app) { throw 'The program folder was not removed.' }
  if (-not (Test-Path $profileDir)) { throw 'Uninstalling removed the browser profile.' }
}

try {
  $ErrorActionPreference = 'Stop'
  if ($part -ne 'app') { Invoke-Step rustup 'update', 'stable', '--no-self-update' }
  switch ($part) {
    'check' {
      Invoke-Step cargo 'clippy', '--locked', '--all-targets', '--', '-D', 'warnings'
      Invoke-Step cargo 'test', '--locked'
      Invoke-Step node 'tests/calendar.js'
    }
    'package' {
      Invoke-Step powershell '-ExecutionPolicy', 'Bypass', '-File', 'installer\build.ps1'
      $installer = "$root\target\installer\Alp-Setup.exe"
      Test-Installer
    }
    'app' {
      $installer = "$root\Alp-Setup.exe"
      Install
      Invoke-Step python '-u', 'tests/app.py', "$env:LOCALAPPDATA\Programs\Alp\alp.exe"
    }
    default { throw "There is no part $part." }
  }
  exit 0
} catch {
  "FAILED: $_"
  exit 1
}
