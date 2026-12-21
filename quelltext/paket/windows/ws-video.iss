; Installer für WS.Video unter Windows (Inno Setup 6). Installiert für den Benutzer, ohne Administratorrechte.
; Aufruf: iscc /DVersion=0.26.3 /DQuelle=<Ordner WS.Video> /DAusgabe=<Zielordner> ws-video.iss
#ifndef Version
  #define Version "0.0.0"
#endif
[Setup]
AppId={{6F1B8F3E-6E1D-4C3B-9C7A-57A1D0E8B1A2}
AppName=WS.Video
AppVersion={#Version}
AppPublisher=Winkelmann.Software
AppPublisherURL=https://winkelmann.software
DefaultDirName={localappdata}\Programs\WS.Video
DefaultGroupName=WS.Video
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#Ausgabe}
OutputBaseFilename=WS.Video-{#Version}-Windows-Setup
SetupIconFile=ws-video.ico
UninstallDisplayIcon={app}\bin\ws-video.exe
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
LicenseFile={#Quelle}\LIZENZ.txt

[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktop"; Description: "Verknüpfung auf dem Desktop"; Flags: unchecked

[Files]
Source: "{#Quelle}\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{group}\WS.Video"; Filename: "{app}\bin\ws-video.exe"
Name: "{userdesktop}\WS.Video"; Filename: "{app}\bin\ws-video.exe"; Tasks: desktop

[Registry]
; Projektdateien (.wsvideo) per Doppelklick öffnen
Root: HKCU; Subkey: "Software\Classes\.wsvideo"; ValueType: string; ValueData: "WSVideo.Projekt"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\WSVideo.Projekt"; ValueType: string; ValueData: "WS.Video-Projekt"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\WSVideo.Projekt\DefaultIcon"; ValueType: string; ValueData: "{app}\bin\ws-video.exe,0"
Root: HKCU; Subkey: "Software\Classes\WSVideo.Projekt\shell\open\command"; ValueType: string; ValueData: """{app}\bin\ws-video.exe"" ""%1"""

[Run]
Filename: "{app}\bin\ws-video.exe"; Description: "WS.Video jetzt starten"; Flags: nowait postinstall skipifsilent
