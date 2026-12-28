// What the installer of NSH (Inno Setup) has to know about the server, which goes on running when
// the app is closed and lies in a folder that updates replace as a whole.

const sections = String.raw`
[InstallDelete]
Type: filesandordirs; Name: "{app}\server"

[UninstallRun]
Filename: "{app}\server\vanish.exe"; Parameters: "service remove --stop"; Flags: runhidden; RunOnceId: "VanishServer"

[UninstallDelete]
; What updates put there is not in the installer's own list.
Type: filesandordirs; Name: "{app}\nsh"
Type: filesandordirs; Name: "{app}\server"
Type: filesandordirs; Name: "{app}\.nsh-updater-old-*"

[Code]
<event('PrepareToInstall')>
function StopVanishServer(var NeedsRestart: Boolean): String;
var
  Server: String;
  Code: Integer;
begin
  Result := '';
  Server := ExpandConstant('{app}\server\vanish.exe');
  if FileExists(Server) then
    if not Exec(Server, 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      Result := 'The server of Vanish does not end. Close Vanish, choose "Stop and quit", and try again.';
end;

function AppIsOpen(): Boolean;
begin
  Result := False;
  try
    TFileStream.Create(ExpandConstant('{#SetupSetting("UninstallDisplayIcon")}'), fmOpenReadWrite).Free;
  except
    Result := True;
  end;
end;

// The uninstaller closes no programs itself. An open app would stay, and start its server again.
<event('InitializeUninstall')>
function AskToClose(): Boolean;
begin
  Result := True;
  while Result and AppIsOpen() do
    Result := SuppressibleMsgBox('{#SetupSetting("AppName")} is still open. Close it and try again.', mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

// Vanish updates itself later without this installer, and Windows would go on showing the old one.
<event('CurStepChanged')>
procedure ForgetVersion(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#SetupSetting("AppId")}_is1', 'DisplayVersion');
end;
`;

/** `script` as NSH wrote it, with the server and a file name of our own. */
export function installer(script, setup) {
  const changed = script.replace(/^OutputBaseFilename=.*$/m, () => `OutputBaseFilename=${setup}`)
    // The offline bundle carries three servers, so a large window finds what they have in common.
    .replace(/^Compression=.*$/m, "Compression=lzma2/ultra64\nLZMAUseSeparateProcess=yes");
  if (!changed.includes(setup) || !changed.includes("ultra64")) throw new Error("The installer script of NSH looks different than expected.");
  return `${changed.trimEnd()}\n${sections}`;
}
