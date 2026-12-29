#define Product "PSF Guard"
#define Studio "PSF Studio"
#define AppKey "com.theatrus.psf-guard"
#define Protocol "psf-studio"
#define Title "PSF Guard and PSF Studio setup"

[Setup]
AppId={#AppKey}
AppName={#Product}
AppVersion={#Version}
AppPublisher=theatrus
AppPublisherURL=https://github.com/theatrus/psf-guard
DefaultDirName={code:InstallFolder}
DefaultGroupName={#Product}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
MinVersion=10.0
SetupIconFile=..\..\icons\icon.ico
Uninstallable=InstallingInno
UninstallDisplayIcon={app}\psf-guard.exe
OutputBaseFilename=PSF-Guard-{#Version}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
ChangesEnvironment=yes
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no
SetupMutex={#AppKey}.setup

[Messages]
SetupAppTitle={#Title}
SetupWindowTitle={#Title}
ReadyLabel1=Setup will install PSF Guard and PSF Studio.
FinishedHeadingLabel=PSF Guard and PSF Studio are installed
FinishedLabel=Choose which apps to open, then click Finish.

[Tasks]
Name: desktopicon; Description: "Create desktop shortcuts for both apps"; Flags: unchecked

[Files]
Source: "{#Payload}\MicrosoftEdgeWebview2Setup.exe"; Flags: dontcopy
Source: "{#Payload}\psf-guard.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: InstallingInno
Source: "{#Payload}\psf-guard-cli.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: InstallingInno
Source: "{#Payload}\psf-studio.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: InstallingInno
Source: "{#Payload}\psf-studio-mcp.exe"; DestDir: "{app}"; Flags: ignoreversion; Check: InstallingInno

[Icons]
Name: "{code:GuardStartFolder}\{#Product}"; Filename: "{app}\psf-guard.exe"; AppUserModelID: "{#AppKey}"; Check: InstallingInno
Name: "{group}\{#Studio}"; Filename: "{app}\psf-studio.exe"; Check: InstallingInno
Name: "{userdesktop}\{#Product}"; Filename: "{app}\psf-guard.exe"; AppUserModelID: "{#AppKey}"; Tasks: desktopicon; Check: CanCreateDesktopLink('{#Product}')
Name: "{userdesktop}\{#Studio}"; Filename: "{app}\psf-studio.exe"; Tasks: desktopicon; Check: CanCreateDesktopLink('{#Studio}')

[Registry]
Root: HKCU; Subkey: "Software\Classes\{#Protocol}"; ValueType: string; ValueData: "URL:PSF Studio"; Check: InstallingInno
Root: HKCU; Subkey: "Software\Classes\{#Protocol}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Check: InstallingInno
Root: HKCU; Subkey: "Software\Classes\{#Protocol}\shell\open\command"; ValueType: string; ValueData: """{app}\psf-studio.exe"" --open-link ""%1"""; Check: InstallingInno

[Run]
Filename: "{app}\psf-guard.exe"; Description: "Open PSF Guard"; Flags: nowait postinstall skipifsilent; Check: ManualInstall
Filename: "{app}\psf-studio.exe"; Description: "Open PSF Studio"; Flags: nowait postinstall skipifsilent unchecked; Check: ManualInstall

[Code]
const
  UninstallRoot = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\';
  LegacyKey = UninstallRoot + '{#Product}';
  LegacyFolderKey = 'Software\theatrus\{#Product}';
  ProtocolKey = 'Software\Classes\{#Protocol}';
  WebViewKey = 'Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';

var
  PreviousFolder, LaunchArgs: String;
  LegacyInstall, Updating, Relaunch, MsiInstall: Boolean;

function MsiEnumRelatedProducts(UpgradeCode: String; Reserved, Index: Cardinal;
  ProductCode: String): Cardinal;
  external 'MsiEnumRelatedProductsW@msi.dll stdcall';

function InstallingInno: Boolean;
begin
  Result := not MsiInstall;
end;

function InstallFolder(Param: String): String;
begin
  if MsiInstall then
    Result := ExpandConstant('{tmp}')
  else if PreviousFolder <> '' then
    Result := PreviousFolder
  else
    Result := ExpandConstant('{localappdata}\{#Product}');
end;

function ManualInstall: Boolean;
begin
  Result := not Updating and not MsiInstall;
end;

function PointsToApp(Link, Binary: String): Boolean;
var
  Shell: Variant;
begin
  Result := False;
  if not FileExists(Link) then
    exit;
  Shell := CreateOleObject('WScript.Shell');
  Result := CompareText(Shell.CreateShortcut(Link).TargetPath, ExpandConstant('{app}\') + Binary) = 0;
end;

function GuardStartFolder(Param: String): String;
var
  Original: String;
begin
  // NSIS put Guard directly in Programs and Studio inside the group.
  // Adopt the original shortcut so uninstall removes it and updates
  // keep the user's pinned shortcut in place.
  Original := ExpandConstant('{userprograms}\{#Product}');
  if PointsToApp(Original + '.lnk', 'psf-guard.exe') then
    Result := ExpandConstant('{userprograms}')
  else
    Result := ExpandConstant('{group}');
end;

function CanCreateDesktopLink(Name: String): Boolean;
var
  Link, Target: String;
begin
  Result := False;
  if MsiInstall then
    exit;
  Link := ExpandConstant('{userdesktop}\') + Name + '.lnk';
  // A passive update must preserve each shortcut independently, even
  // when the previous installation selected the task for both apps.
  if not FileExists(Link) then begin
    Result := not Updating;
    exit;
  end;
  if Name = '{#Product}' then
    Target := 'psf-guard.exe'
  else
    Target := 'psf-studio.exe';
  Result := PointsToApp(Link, Target);
end;

procedure ReadUpdaterArguments;
var
  Tail: String;
  Marker: Integer;
begin
  // Tauri sends /P /UPDATE /R /ARGS followed by the original Windows command line.
  // Keep its quoting intact, including spaces in catalog paths.
  Tail := GetCmdTail;
  Marker := Pos(' /ARGS', Uppercase(Tail));
  if Marker > 0 then begin
    LaunchArgs := Trim(Copy(Tail, Marker + 6, Length(Tail)));
    Tail := Copy(Tail, 1, Marker - 1);
  end;
  Tail := ' ' + Uppercase(Tail) + ' ';
  Updating := Pos(' /UPDATE ', Tail) > 0;
  Relaunch := Updating and (Pos(' /R ', Tail) > 0);
end;

procedure UpgradeMsi;
var
  Package, Options, Args: String;
  Code: Integer;
begin
  // Keep the machine-wide MSI registration and let Windows Installer upgrade it.
  // The signed setup pins the exact package, even for an offline sibling file.
  Package := ExpandConstant('{src}\{#MsiName}');
  if not FileExists(Package) then begin
    DownloadTemporaryFile('{#MsiUrl}', '{#MsiName}', '{#MsiHash}', nil);
    Package := ExpandConstant('{tmp}\{#MsiName}');
  end;
  if CompareText(GetSHA256OfFile(Package), '{#MsiHash}') <> 0 then
    RaiseException('The PSF Guard MSI failed verification. Download the matching MSI again.');
  Options := '/i "' + Package + '" /norestart';
  if WizardSilent then
    Options := Options + ' /quiet'
  else if Updating then
    Options := Options + ' /passive';
  if Relaunch then begin
    Args := LaunchArgs;
    StringChangeEx(Args, '"', '""', True);
    Options := Options + ' AUTOLAUNCHAPP=True LAUNCHAPPARGS="' + Args + '"';
  end;
  if not Exec(ExpandConstant('{sys}\msiexec.exe'), Options, '', SW_SHOWNORMAL,
    ewWaitUntilTerminated, Code) then
    RaiseException('Could not start Windows Installer. ' + SysErrorMessage(Code));
  if (Code <> 0) and (Code <> 3010) then
    RaiseException('Windows Installer could not update PSF Guard. Error ' + IntToStr(Code) + '.');
end;

function InitializeSetup: Boolean;
var
  ProductCode, Command, Binary: String;
  Status: Cardinal;
begin
  Result := False;
  ReadUpdaterArguments;
  ProductCode := StringOfChar(#0, 39);
  Status := MsiEnumRelatedProducts('{#MsiUpgradeCode}', 0, 0, ProductCode);
  MsiInstall := Status = 0;
  if MsiInstall then begin
    if RegKeyExists(HKCU, LegacyKey) or RegKeyExists(HKCU, UninstallRoot + '{#AppKey}_is1') then
      RaiseException('Both per-user and machine-wide installations exist. Choose one in Installed apps before updating.');
    Result := True;
    exit;
  end;
  if Status <> 259 then
    RaiseException('Could not check the existing PSF Guard MSI installation.');

  LegacyInstall := RegKeyExists(HKCU, LegacyKey);
  if LegacyInstall then begin
    if not RegQueryStringValue(HKCU, LegacyKey, 'InstallLocation', PreviousFolder) or
       not RegQueryStringValue(HKCU, LegacyKey, 'UninstallString', Command) or
       not RegQueryStringValue(HKCU, LegacyKey, 'MainBinaryName', Binary) then
      RaiseException('Could not read the existing PSF Guard installation.');
    PreviousFolder := RemoveBackslashUnlessRoot(RemoveQuotes(PreviousFolder));
    if (PreviousFolder = '') or (CompareText(Binary, 'psf-guard.exe') <> 0) or
       (CompareText(RemoveQuotes(Command), PreviousFolder + '\uninstall.exe') <> 0) or
       not FileExists(PreviousFolder + '\psf-guard.exe') then
      RaiseException('Check the existing PSF Guard installation before running setup again.');
  end else
    RegQueryStringValue(HKCU, UninstallRoot + '{#AppKey}_is1', 'InstallLocation', PreviousFolder);
  Result := True;
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := MsiInstall or Updating or ((PreviousFolder <> '') and (PageID = wpSelectDir));
end;

procedure InitializeWizard;
begin
  if LegacyInstall and (FileExists(ExpandConstant('{userdesktop}\{#Product}.lnk')) or
    FileExists(ExpandConstant('{userdesktop}\{#Studio}.lnk'))) then
    WizardSelectTasks('desktopicon');
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  // Inno keeps the first page even if ShouldSkipPage skips every wizard page.
  // Advance it after the wizard is visible so /P only shows installation progress.
  if (Updating or MsiInstall) and not WizardSilent and ((CurPageID = wpReady) or (CurPageID = wpFinished)) then
    PostMessage(WizardForm.NextButton.Handle, $00F5, 0, 0); // BM_CLICK
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Version: String;
  Code: Integer;
begin
  Result := '';
  if MsiInstall then begin
    UpgradeMsi;
    exit;
  end;
  if (PreviousFolder <> '') and
    (CompareText(RemoveBackslashUnlessRoot(WizardDirValue), RemoveBackslashUnlessRoot(PreviousFolder)) <> 0) then begin
    Result := 'Install the update in the existing PSF Guard folder.';
    exit;
  end;
  if (RegQueryStringValue(HKLM32, WebViewKey, 'pv', Version) or
    RegQueryStringValue(HKCU, WebViewKey, 'pv', Version)) and
    (Version <> '') and (Version <> '0.0.0.0') then
    exit;
  ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
  if not Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install',
    '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    Result := 'Install Microsoft Edge WebView2 Runtime and run setup again.';
end;

procedure UpdatePath(Installing: Boolean);
var
  Path, Folder, Entry, Remaining: String;
  Index: Integer;
  Found: Boolean;
begin
  Folder := ExpandConstant('{app}');
  RegQueryStringValue(HKCU, 'Environment', 'Path', Path);
  Remaining := '';
  Found := False;
  for Index := 1 to Length(Path) + 1 do begin
    if (Index <= Length(Path)) and (Path[Index] <> ';') then begin
      Entry := Entry + Path[Index];
      continue;
    end;
    if CompareText(RemoveBackslashUnlessRoot(RemoveQuotes(Trim(Entry))), Folder) = 0 then
      Found := True
    else if Entry <> '' then
      Remaining := Remaining + Entry + ';';
    Entry := '';
  end;
  if Installing and not Found then begin
    if (Path <> '') and (Path[Length(Path)] <> ';') then
      Path := Path + ';';
    if not RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path + Folder) then
      RaiseException('Could not add the PSF Guard folder to your PATH.');
  end else if not Installing and Found then begin
    if Remaining <> '' then
      SetLength(Remaining, Length(Remaining) - 1);
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Remaining);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Code: Integer;
begin
  if MsiInstall then
    exit;
  if CurStep = ssPostInstall then begin
    UpdatePath(True);
    if LegacyInstall then begin
      // The old uninstaller would delete the newly installed files and shortcuts.
      // Retire it only after Inno has written its own uninstall registration.
      if not RegDeleteKeyIncludingSubkeys(HKCU, LegacyKey) then
        RaiseException('Could not remove the previous PSF Guard uninstall entry.');
      RegDeleteValue(HKCU, LegacyFolderKey, '');
      RegDeleteKeyIfEmpty(HKCU, LegacyFolderKey);
      DeleteFile(PreviousFolder + '\uninstall.exe');
    end;
  end;
  if (CurStep = ssDone) and Relaunch then
    Exec(ExpandConstant('{app}\psf-guard.exe'), LaunchArgs, '', SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Command: String;
begin
  if CurUninstallStep = usUninstall then begin
    UpdatePath(False);
    if RegQueryStringValue(HKCU, ProtocolKey + '\shell\open\command', '', Command) and
      (CompareText(Command, ExpandConstant('"{app}\psf-studio.exe" --open-link "%1"')) = 0) then
      RegDeleteKeyIncludingSubkeys(HKCU, ProtocolKey);
  end;
end;
