; The installer for Windows, made with Inno Setup:  ISCC /DVersion=1.2.3 /DFiles=folder install\kolay.iss
; It is for one person and needs no administrator. The same file installs, updates and repairs.
#ifndef Version
  #error Give the version: /DVersion=1.2.3
#endif
#ifndef Files
  #error Give the folder with kolay.exe and the licenses: /DFiles=folder
#endif

[Setup]
; Windows knows Kolay by this number, so it must never change.
AppId={{7C0B1D0E-5B0C-4C59-9C0E-3F6B8A2D41E7}
AppName=Kolay
AppVersion={#Version}
AppVerName=Kolay {#Version}
AppPublisher=Kolay
AppPublisherURL=https://kolaylang.com
AppSupportURL=https://github.com/ademcck/kolaylang/issues
AppUpdatesURL=https://kolaylang.com/download
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\Kolay
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
DisableProgramGroupPage=yes
ChangesEnvironment=yes
; A running kolay.exe gets another name instead, see below, so no program has to be closed.
CloseApplications=no
SetupIconFile=..\docs\images\kolay.ico
UninstallDisplayIcon={app}\kolay.exe
UninstallDisplayName=Kolay
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputBaseFilename=kolay-windows-x64-setup

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"

[Messages]
en.FinishedLabelNoIcons=Kolay is installed.%n%nOpen a new terminal and write:  kolay%n%nTerminals that are already open do not know it yet.
tr.FinishedLabelNoIcons=Kolay kuruldu.%n%nYeni bir terminal açıp şunu yazın:  kolay%n%nAçık olan terminaller onu henüz tanımaz.

[CustomMessages]
en.AddPath=Add to PATH, so that "kolay" works in every folder
tr.AddPath=PATH'e ekle, böylece "kolay" her klasörde çalışır
en.OpenGuide=Open the guide
tr.OpenGuide=Rehberi aç
en.DeletePackages=Delete the downloaded packages too?%n%nYour own projects are not touched. They download their packages again when Kolay is back.
tr.DeletePackages=İndirilen paketler de silinsin mi?%n%nKendi projelerinize dokunulmaz. Kolay yeniden kurulursa paketlerini tekrar indirirler.
en.Busy=kolay.exe cannot be replaced. Close the programs that use it and try again.
tr.Busy=kolay.exe değiştirilemiyor. Onu kullanan programları kapatıp yeniden deneyin.

[Tasks]
Name: "path"; Description: "{cm:AddPath}"

[Files]
Source: "{#Files}\*"; DestDir: "{app}"; Flags: ignoreversion

[Run]
Filename: "{app}\kolay.exe"; Parameters: "setup"; Flags: runhidden; Tasks: path
Filename: "https://kolaylang.com/learn"; Description: "{cm:OpenGuide}"; Flags: postinstall shellexec nowait skipifsilent unchecked

[UninstallRun]
Filename: "{app}\kolay.exe"; Parameters: "setup --remove"; Flags: runhidden; RunOnceId: "path"

[UninstallDelete]
Type: files; Name: "{app}\kolay-old*.exe"

[Code]
var
  Moved: String;

{ Windows does not let a running program be overwritten, but it can get another name. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Found: TFindRec;
  N: Integer;
begin
  Result := '';
  if FindFirst(ExpandConstant('{app}\kolay-old*.exe'), Found) then
  try
    repeat DeleteFile(ExpandConstant('{app}\') + Found.Name); until not FindNext(Found);
  finally
    FindClose(Found);
  end;
  if not FileExists(ExpandConstant('{app}\kolay.exe')) then exit;
  for N := 1 to 99 do begin
    Moved := ExpandConstant('{app}\kolay-old') + IntToStr(N) + '.exe';
    if not FileExists(Moved) and RenameFile(ExpandConstant('{app}\kolay.exe'), Moved) then exit;
  end;
  Moved := '';
  Result := CustomMessage('Busy');
end;

{ The old one goes if nobody uses it, and comes back if the new one did not arrive. }
procedure DeinitializeSetup();
begin
  if Moved = '' then exit;
  if FileExists(ExpandConstant('{app}\kolay.exe')) then DeleteFile(Moved)
  else RenameFile(Moved, ExpandConstant('{app}\kolay.exe'));
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Packages: String;
begin
  if (Step <> usPostUninstall) or UninstallSilent then exit;
  Packages := ExpandConstant('{localappdata}\kolay\packages');
  if DirExists(Packages) and (MsgBox(CustomMessage('DeletePackages'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then begin
    DelTree(Packages, True, True, True);
    RemoveDir(ExpandConstant('{localappdata}\kolay'));
  end;
end;
