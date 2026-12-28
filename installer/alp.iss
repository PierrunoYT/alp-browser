; Copyright (C) 2026 PierrunoYT
; SPDX-License-Identifier: GPL-3.0-or-later
; Additional permission under GPLv3 section 7: see LICENSE-EXCEPTION.md.
;
; Inno Setup script. Build it with installer/build.ps1, which passes in the defines used here.

#if Ver < EncodeVer(6, 3, 0)
  #error Alp needs Inno Setup 6.3 or later
#endif

[Setup]
; Identifies Alp to Windows. Never change it, or updates install a second copy.
AppId={{56E271E5-D21F-4609-8456-27A4B4D34185}
AppName=Alp
AppVersion={#Version}
AppPublisher=PierrunoYT
AppPublisherURL=https://github.com/PierrunoYT/alp-browser
AppSupportURL=https://github.com/PierrunoYT/alp-browser/issues
AppCopyright=Copyright (C) 2026 PierrunoYT
VersionInfoVersion={#Version}
; Installs for the current user, without administrator rights. The browser profile is in
; {localappdata}\Alp, so the program must not be installed there.
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Alp
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
WizardStyle=modern
SetupIconFile={#Icon}
UninstallDisplayIcon={app}\alp.exe
UninstallDisplayName=Alp
OutputBaseFilename=Alp-Setup
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[CustomMessages]
en.InstallingWebView2=Installing the Microsoft Edge WebView2 Runtime...
de.InstallingWebView2=Microsoft Edge WebView2 Runtime wird installiert...
en.WebView2Failed=Alp needs the Microsoft Edge WebView2 Runtime, which could not be installed. Check your internet connection and try again.
de.WebView2Failed=Alp benötigt die Microsoft Edge WebView2 Runtime, die nicht installiert werden konnte. Prüfen Sie die Internetverbindung und versuchen Sie es erneut.
en.ProfileFolder=Alp keeps your browsing data in this folder. Go back and choose another one.
de.ProfileFolder=Alp speichert in diesem Ordner Ihre Browserdaten. Gehen Sie zurück und wählen Sie einen anderen.
en.CloseAlp=Alp is still running. Close it, then try again.
de.CloseAlp=Alp läuft noch. Schließen Sie es und versuchen Sie es erneut.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\LICENSE-EXCEPTION.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Alp"; Filename: "{app}\alp.exe"
Name: "{autodesktop}\Alp"; Filename: "{app}\alp.exe"; Tasks: desktopicon

; Has Windows offer Alp as default browser. Only the user can choose it, in the settings of Windows.
[Registry]
Root: HKCU; Subkey: "Software\Classes\AlpHTML"; ValueType: string; ValueData: "Alp HTML Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AlpHTML\DefaultIcon"; ValueType: string; ValueData: "{app}\alp.exe,0"
Root: HKCU; Subkey: "Software\Classes\AlpHTML\shell\open\command"; ValueType: string; ValueData: """{app}\alp.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp"; ValueType: string; ValueData: "Alp"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\DefaultIcon"; ValueType: string; ValueData: "{app}\alp.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\shell\open\command"; ValueType: string; ValueData: """{app}\alp.exe"""
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Alp"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "A small, simple web browser"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\alp.exe,0"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities\Startmenu"; ValueType: string; ValueName: "StartMenuInternet"; ValueData: "Alp"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "AlpHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "AlpHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "AlpHTML"
Root: HKCU; Subkey: "Software\Clients\StartMenuInternet\Alp\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "AlpHTML"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Alp"; ValueData: "Software\Clients\StartMenuInternet\Alp\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\alp.exe"; Description: "{cm:LaunchProgram,Alp}"; Flags: nowait postinstall skipifsilent

[Code]
const
  // Microsoft's documented key for detecting the runtime, and its small online installer.
  WebView2Key = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  WebView2Url = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703';
  WebView2Setup = 'MicrosoftEdgeWebview2Setup.exe';

// This version is the first with everything that Alp needs (ICoreWebView2Profile8). Alp does not start with an older
// one, see OLDEST_WEBVIEW2 in src/platform/windows.rs.
function HasWebView2(const RootKey: Integer): Boolean;
var
  Text: String;
  Version: Int64;
begin
  Result := RegQueryStringValue(RootKey, WebView2Key, 'pv', Text)
    and StrToVersion(Text, Version)
    and (ComparePackedVersion(Version, PackVersionComponents(120, 0, 2210, 55)) >= 0);
end;

function WebView2Installed: Boolean;
begin
  Result := HasWebView2(HKLM32) or HasWebView2(HKCU);
end;

// Whether Microsoft has signed this file, and nobody has changed it since.
function IsFromMicrosoft(const FileName: String): Boolean;
var
  ExitCode: Integer;
  Name, Command: String;
begin
  Name := FileName;
  StringChangeEx(Name, '''', '''''', True);
  // Started by PowerShell 7, Windows PowerShell would otherwise look for its modules in the wrong place.
  Command := '$env:PSModulePath = "$PSHOME\Modules"; '
    + '$signature = Get-AuthenticodeSignature -LiteralPath ''' + Name + '''; '
    + 'if ($signature.Status -ne ''Valid'' -or '
    + '$signature.SignerCertificate.Subject -notmatch ''(^|, )O=Microsoft Corporation(,|$)'') { exit 1 }';
  StringChangeEx(Command, '"', '\"', True);
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "' + Command + '"', '', SW_HIDE,
    ewWaitUntilTerminated, ExitCode) and (ExitCode = 0);
end;

// A non-empty result stops the installation and is shown to the user.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExitCode: Integer;
begin
  Result := '';
  if Pos(Lowercase(ExpandConstant('{localappdata}\Alp\')),
    Lowercase(AddBackslash(ExpandFileName(ExpandConstant('{app}'))))) = 1 then
  begin
    Result := CustomMessage('ProfileFolder');
    Exit;
  end;
  if WebView2Installed then
    Exit;
  WizardForm.PreparingLabel.Caption := CustomMessage('InstallingWebView2');
  WizardForm.PreparingLabel.Visible := True;
  try
    DownloadTemporaryFile(WebView2Url, WebView2Setup, '', nil);
    if IsFromMicrosoft(ExpandConstant('{tmp}\' + WebView2Setup)) then
      Exec(ExpandConstant('{tmp}\' + WebView2Setup), '/silent /install', '', SW_SHOW,
        ewWaitUntilTerminated, ExitCode)
    else
      Log('The WebView2 setup does not have the signature of Microsoft.');
  except
    Log(GetExceptionMessage);
  end;
  if not WebView2Installed then
    Result := CustomMessage('WebView2Failed');
end;

// Windows does not let anyone write to a program that is running.
function AlpRunning: Boolean;
var
  Exe: String;
begin
  Result := False;
  Exe := ExpandConstant('{app}\alp.exe');
  if FileExists(Exe) then
    try
      TFileStream.Create(Exe, fmOpenReadWrite).Free;
    except
      Result := True;
    end;
end;

// Alp starts the installer with this to update itself.
function StartsAlpAgain: Boolean;
var
  Index: Integer;
begin
  Result := False;
  for Index := 1 to ParamCount do
    Result := Result or (CompareText(ParamStr(Index), '/RELAUNCH') = 0);
end;

var
  Installed: Boolean;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
end;

// Also after a failure, as Alp has closed for the update. A window that is still open can go on then.
procedure DeinitializeSetup;
var
  ExitCode: Integer;
begin
  if StartsAlpAgain then
    try
      if Installed or not AlpRunning then
        Exec(ExpandConstant('{app}\alp.exe'), '', '', SW_SHOWNORMAL, ewNoWait, ExitCode);
    except
      Log(GetExceptionMessage);
    end;
end;

// Updates close Alp, but the uninstaller cannot, and would leave the program behind.
function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and AlpRunning do
    Result := SuppressibleMsgBox(CustomMessage('CloseAlp'), mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;
