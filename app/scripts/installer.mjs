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
    Exec(Server, 'stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
`;

/** `script` as NSH wrote it, with the server and a file name of our own. */
export function installer(script, setup) {
  const changed = script.replace(/^OutputBaseFilename=.*$/m, () => `OutputBaseFilename=${setup}`)
    // Node.js and three servers: a large window finds what they have in common.
    .replace(/^Compression=.*$/m, "Compression=lzma2/ultra64\nLZMAUseSeparateProcess=yes");
  if (!changed.includes(setup) || !changed.includes("ultra64")) throw new Error("The installer script of NSH looks different than expected.");
  return `${changed.trimEnd()}\n${sections}`;
}
