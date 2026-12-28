# Copyright (C) 2026 PierrunoYT
# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.

# Installs what building and testing Alp needs on a new Windows machine of instabox.sh. For a new snapshot:
#   instabox create --name alp-windows --template windows --secrets none --no-vault
#   instabox push alp-windows .github/windows/setup.ps1 /c/Users/dev/setup.ps1
#   instabox exec --timeout 600 alp-windows -- 'powershell -ExecutionPolicy Bypass -File C:/Users/dev/setup.ps1'
#   instabox snapshot save alp-windows --name alp-windows-3
# Then change the name in run.sh, and delete the machine and the old snapshot.
$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = 'Tls12'
$temp = "$env:TEMP\tools"
New-Item -ItemType Directory -Force $temp | Out-Null

function Get-Tool($url, $file) {
  Invoke-WebRequest $url -OutFile "$temp\$file" -UseBasicParsing
  "$temp\$file"
}
function Install-Tool($file, [string[]]$options) {
  $process = Start-Process $file $options -PassThru -Wait
  # 3010 asks for a restart.
  if ($process.ExitCode -notin 0, 3010) { throw "$file ended with $($process.ExitCode)." }
}

Install-Tool (Get-Tool 'https://www.python.org/ftp/python/3.13.9/python-3.13.9-amd64.exe' 'python.exe') '/quiet', 'InstallAllUsers=1', 'PrependPath=1', 'Include_test=0'
Install-Tool 'msiexec.exe' '/i', (Get-Tool 'https://nodejs.org/dist/v22.21.0/node-v22.21.0-x64.msi' 'node.msi'), '/quiet', '/norestart'
$releases = Invoke-RestMethod 'https://api.github.com/repos/jrsoftware/issrc/releases?per_page=30'
$inno = ($releases | Where-Object tag_name -like 'is-6_*')[0].assets | Where-Object name -like 'innosetup-*.exe'
Install-Tool (Get-Tool @($inno)[0].browser_download_url 'inno.exe') '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/ALLUSERS'
Install-Tool (Get-Tool 'https://aka.ms/vs/17/release/vs_BuildTools.exe' 'vs.exe') '--quiet', '--wait', '--norestart', '--nocache', '--add', 'Microsoft.VisualStudio.Workload.VCTools', '--includeRecommended'
Install-Tool (Get-Tool 'https://win.rustup.rs/x86_64' 'rustup-init.exe') '-y', '--profile', 'minimal', '--component', 'clippy'
# The machines come with an old WebView2. Before version 150, it leaves out some scripts of the ad blocker.
Install-Tool (Get-Tool 'https://go.microsoft.com/fwlink/p/?LinkId=2124701' 'webview2.exe') '/silent', '/install'
Remove-Item -Recurse $temp
'Everything is installed.'
