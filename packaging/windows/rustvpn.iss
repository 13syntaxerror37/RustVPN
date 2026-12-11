; Inno Setup script for RustVPN on Windows x64.
; Build: iscc /DStage=<install dir> /DVersion=<x.y.z> packaging\windows\rustvpn.iss
; The stage holds rustvpn.exe, rustvpn-service.exe, wintun.dll and the Qt
; runtime from windeployqt. Sign the executables before packaging.
#ifndef Version
  #define Version "0.9.3"
#endif
#ifndef Stage
  #error Pass /DStage=<directory produced by cmake --install and windeployqt>
#endif

[Setup]
AppId={{6F1E1A4E-5B0C-4C2E-9A51-52757374564E}
AppName=RustVPN
AppVersion={#Version}
AppPublisher=RustVPN
DefaultDirName={autopf}\RustVPN
DefaultGroupName=RustVPN
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
PrivilegesRequired=admin
OutputBaseFilename=RustVPN-{#Version}-windows-x64
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
UninstallDisplayIcon={app}\rustvpn.exe
LicenseFile=..\..\LICENSE

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\RustVPN"; Filename: "{app}\rustvpn.exe"

[Run]
; Register the service and authorize the user running Setup, as install.sh
; does on Linux. To authorize another account later, run as administrator:
;   "C:\Program Files\RustVPN\rustvpn-service.exe" --install-service <DOMAIN\user>
; The service is registered from [Code] (CurStepChanged) so a failure is shown.
Filename: "{app}\rustvpn.exe"; Description: "Start RustVPN"; Flags: nowait postinstall skipifsilent runasoriginaluser

[UninstallRun]
; Stopping the service removes its firewall filters, routes and DNS policy.
Filename: "{app}\rustvpn-service.exe"; Parameters: "--uninstall-service"; Flags: runhidden waituntilterminated; RunOnceId: "RemoveService"

[UninstallDelete]
; Service state, saved WARP credentials and the kill switch setting.
Type: filesandordirs; Name: "{commonappdata}\RustVPN"

[Code]
// Register and start the service for the user running Setup, and show the
// reason when that fails instead of leaving the app without its service.
procedure CurStepChanged(CurStep: TSetupStep);
var
  ResultCode: Integer;
  Details: AnsiString;
  Service: String;
begin
  if CurStep <> ssPostInstall then Exit;
  Service := ExpandConstant('{app}\rustvpn-service.exe');
  WizardForm.StatusLabel.Caption := 'Installing the RustVPN service...';
  if not Exec(Service, '--install-service "' + GetUserNameString + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    ResultCode := -1;
  if ResultCode <> 0 then begin
    Details := '';
    LoadStringFromFile(ExpandConstant('{commonappdata}\RustVPN\service.log'), Details);
    SuppressibleMsgBox('The RustVPN service could not be installed (code ' + IntToStr(ResultCode) + ').' + #13#10#13#10 +
      String(Details) + #13#10 + 'To retry, run this as administrator:' + #13#10 +
      '"' + Service + '" --install-service "' + GetUserNameString + '"', mbError, MB_OK, IDOK);
  end;
end;

// Stop the running service so its executable can be replaced on upgrade.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\sc.exe'), 'stop RustVPN', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Sleep(3000);
  Result := '';
end;
