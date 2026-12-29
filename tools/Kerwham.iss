#ifndef ReleaseVersion
  #error Compile with New-WindowsInstaller.ps1 to read the version from the tested package.
#endif
#define MediaFile "ffmpeg-9.1-full_build-shared.7z"
#define MediaHash "6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7"

[Setup]
AppName=Kerwham
AppVersion={#ReleaseVersion}
AppVerName=Kerwham {#ReleaseVersion}
AppPublisher=Kerwham
VersionInfoVersion={#FileVersion}
VersionInfoTextVersion={#ReleaseVersion}
VersionInfoProductTextVersion={#ReleaseVersion}
#ifdef IsolatedTest
VersionInfoDescription=Kerwham Isolated Installer Test
#else
VersionInfoDescription=Kerwham Beta Installer
#endif
SetupArchitecture=x64
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.22000
PrivilegesRequired=lowest
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableWelcomePage=yes
DisableReadyPage=no
WizardStyle=modern dynamic windows11
SetupIconFile=Kerwham.ico
UninstallDisplayIcon={app}\Kerwham.ico
CloseApplications=no
RestartApplications=no
Compression=lzma2
SolidCompression=yes
#ifdef IsolatedTest
AppId=Kerwham.InstallTest
DefaultDirName={src}\App
CreateUninstallRegKey=no
OutputBaseFilename=KerwhamTestSetup
#define Shortcut "{src}\Kerwham"
#else
AppId=Kerwham.Desktop.x64
DefaultDirName={localappdata}\Programs\Kerwham
AppMutex=Local\Kerwham.Desktop.1
SetupMutex=Local\Kerwham.Setup.1
OutputBaseFilename=KerwhamSetup
#define Shortcut "{userprograms}\Kerwham"
#endif

[Messages]
SetupAppRunningError=Quit Kerwham from the notification area and close the editor before installing.%n%nChoose OK to try again or Cancel to exit.
UninstallAppRunningError=Quit Kerwham from the notification area and close the editor before uninstalling.%n%nChoose OK to try again or Cancel to exit.
FinishedLabel=Kerwham is ready. Find it in the Start menu. Review your audio sources before choosing a game window.

[Files]
; Only the verified temporary copy of the portable helper runs during setup.
Source: "payload\Kerwham-Setup.exe"; Flags: dontcopy
#include "media.iss"
Source: "payload\kerwham.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "payload\kerwham-editor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "payload\Kerwham-source.zip"; DestDir: "{app}"; Flags: ignoreversion
Source: "payload\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
Source: "Kerwham.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{#Shortcut}"; Filename: "{app}\kerwham.exe"; WorkingDir: "{app}"; IconFilename: "{app}\Kerwham.ico"

#ifndef IsolatedTest
[Run]
Filename: "{app}\kerwham.exe"; Description: "Open Kerwham"; WorkingDir: "{app}"; Flags: nowait postinstall unchecked skipifsilent
#endif

[Code]
var
  Media: TDownloadWizardPage;
  Prepared: Boolean;

procedure InitializeWizard;
begin
  Media := CreateDownloadPage('Getting media tools',
    'Downloading and verifying FFmpeg for recording and editing.', nil);
  Media.ShowBaseNameInsteadOfUrl := True;
end;

function UpdateReadyMemo(Space, NewLine, UserInfo, DirInfo, TypeInfo,
  ComponentsInfo, GroupInfo, TasksInfo: String): String;
begin
  Result := 'Install Kerwham for this Windows account' + NewLine +
    Space + ExpandConstant('{app}') + NewLine + NewLine +
    'Included' + NewLine +
    Space + 'Recorder, gallery, clip editor and Start menu shortcut' + NewLine + NewLine +
    'One-time download' + NewLine +
    Space + 'FFmpeg 9.1 from www.gyan.dev (60 MiB)' + NewLine + NewLine +
    'Your clips, recording preferences and sign-in settings stay as they are.';
end;

function HasFiles(const Folder: String): Boolean;
var
  Entry: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Folder) + '*', Entry) then
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
        Result := True;
        Exit;
      end;
    until not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
end;

function CheckDestination(const Dest: String): String;
var
  Shortcut: String;
begin
  { Uninstaller filenames alone do not establish ownership of a folder. }
  Shortcut := ExpandConstant('{#Shortcut}.lnk');
  if FileExists(Dest) or (DirExists(Dest) and HasFiles(Dest)) then
    Result := 'The Kerwham folder is in use. Uninstall the previous beta or move the existing files before installing.'
  else if FileExists(Shortcut) or DirExists(Shortcut) then
    Result := 'A Kerwham shortcut already exists. Move the existing shortcut before installing.'
  else
    Result := '';
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExitCode: Integer;
  Dest: String;
begin
  Dest := ExpandConstant('{app}');
#ifdef IsolatedTest
  if CompareText(Dest, ExpandConstant('{src}\App')) <> 0 then
#else
  if CompareText(Dest, ExpandConstant('{localappdata}\Programs\Kerwham')) <> 0 then
#endif
  begin
    Result := 'Use the default Kerwham installation folder.';
    Exit;
  end;
  if not FileExists(ExpandConstant('{sys}\mfplat.dll')) then begin
    Result := 'Windows media features are missing. Enable the Windows Media Feature Pack and try again.';
    Exit;
  end;
  Result := CheckDestination(Dest);
  if (Result <> '') or Prepared then Exit;
#ifndef IsolatedTest
  Media.Clear;
  Media.Add('https://www.gyan.dev/ffmpeg/builds/packages/{#MediaFile}',
    '{#MediaFile}', '{#MediaHash}');
#endif
  Media.Show;
  try
    try
#ifdef IsolatedTest
      { No network in the test build. The same helper verifies the archive
        and its nine media files before setup can write to the destination. }
      if not CopyFile(ExpandConstant('{src}\{#MediaFile}'),
        ExpandConstant('{tmp}\{#MediaFile}'), True) then begin
        Result := 'Cannot stage the isolated test archive.';
        Exit;
      end;
#else
      Media.Download;
#endif
      Media.SetText('Verifying and preparing the media files...', '');
      ExtractTemporaryFile('Kerwham-Setup.exe');
      if not Exec(ExpandConstant('{tmp}\Kerwham-Setup.exe'), '--offline',
        ExpandConstant('{tmp}'), SW_HIDE, ewWaitUntilTerminated, ExitCode) or
        (ExitCode <> 0) then
        Result := 'Media preparation failed. Check available space and Windows archive support, then retry.'
      else
        Prepared := True;
    except
      if Media.AbortedByUser then
        Result := 'Download canceled. You can retry or exit setup.'
      else
        Result := 'Could not prepare the required media tools. ' + GetExceptionMessage;
    end;
  finally
    Media.Hide;
  end;
  { Files may have appeared while the media tools were downloading. }
  if Prepared then Result := CheckDestination(Dest);
end;

#ifndef IsolatedTest
{ RegQueryStringValue also accepts expandable strings. The recorder owns
  only REG_SZ with a single terminating NUL, at most 260 UTF-16 units.
  Ask for the stored size before reading, since RegGetValue can add a NUL. }
function ReadStartupSize(Root: HKEY; Key, Name: String; Flags: Cardinal;
  var Kind: Cardinal; Data: NativeUInt; var Bytes: Cardinal): Integer;
  external 'RegGetValueW@advapi32.dll stdcall uninstallonly';

const
  RawString = $10000002; { RRF_NOEXPAND or RRF_RT_REG_SZ }

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Key, Expected, Value: String;
  Kind, Bytes: Cardinal;
begin
  if Step <> usUninstall then Exit;
  Key := 'Software\Microsoft\Windows\CurrentVersion\Run';
  Expected := ExpandConstant('"{app}\kerwham.exe" --sign-in');
  if Length(Expected) >= 260 then Exit;
  { Synchronous size query only. NULL data, separate live DWORD outputs. }
  Bytes := 0;
  if (ReadStartupSize(HKCU, Key, 'Kerwham', RawString, Kind, 0, Bytes) <> 0)
    or (Kind <> 1) or (Bytes <> 2 * (Length(Expected) + 1)) then Exit;
  if RegQueryStringValue(HKCU, Key, 'Kerwham', Value) and (Value = Expected) then
    if not RegDeleteValue(HKCU, Key, 'Kerwham') then
      Log('Unable to remove Kerwham from sign-in startup.');
end;
#endif
