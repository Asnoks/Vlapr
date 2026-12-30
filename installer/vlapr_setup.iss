; Vlapr Media Player - Inno Setup 7 Installer Script
; Packages ONLY clean compiled runtime binaries (zero source code or build tools).

#define AppName "Vlapr"
#define AppFullName "Vlapr Media Player"
#ifndef AppVersion
  #define AppVersion "1.0.3"
#endif
#define AppPublisher "Vlapr"
#define AppExeName "vlapr.exe"

[Setup]
AppId={{7D8A3C9E-4B12-4F6E-A91D-2C5E8F0B4A17}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
CloseApplications=yes
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no

; Modern dark styling matching Vlapr's espresso + coral identity
WizardStyle=modern dark windows11
SetupIconFile=..\assets\vlapr.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppFullName}
WizardImageFile=wizard_side.png
WizardSmallImageFile=wizard_small.png
WizardImageStretch=yes

; Maximum compression into a single clean setup executable
Compression=lzma2/max
SolidCompression=yes

; Output installer location
OutputDir=..\release
OutputBaseFilename=Vlapr-Setup-{#AppVersion}

; Embedded Windows Version Info on the installer executable
VersionInfoVersion=1.0.3.0
VersionInfoProductName={#AppName}
VersionInfoProductVersion=1.0.3.0
VersionInfoDescription={#AppFullName} Setup
VersionInfoCompany={#AppPublisher}
VersionInfoCopyright=Copyright (C) 2026 {#AppPublisher}

; Always open Setup in English by default
LanguageDetectionMethod=none
ShowLanguageDialog=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"
Name: "registerassoc"; Description: "Register Vlapr in Windows ""Open With"" && Default Apps"; GroupDescription: "Windows integration:"

[Files]
; Strictly runtime-only binaries (zero source files, zero Rust toolchain, zero build artifacts)
Source: "..\vlapr.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\libmpv-2.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vulkan-1.dll"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Comment: "{#AppFullName}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Comment: "{#AppFullName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Parameters: "--init-prefs --lang={code:GetSelectedLang} --accent={code:GetSelectedAccent}"; Flags: runhidden waituntilterminated; Check: ShouldInitPrefs
Filename: "{app}\{#AppExeName}"; Parameters: "--register"; Flags: runhidden waituntilterminated; Tasks: registerassoc
Filename: "{app}\{#AppExeName}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#AppExeName}"; Flags: nowait postinstall; Check: ShouldRelaunchSilent

[UninstallRun]
Filename: "{app}\{#AppExeName}"; Parameters: "--unregister"; RunOnceId: "UnregisterVlapr"; Flags: runhidden waituntilterminated

[UninstallDelete]
Type: filesandordirs; Name: "{userappdata}\vlapr\shader_cache"

[Code]
var
  PrefsPage: TWizardPage;
  LangPanel: TPanel;
  ThemePanel: TPanel;
  RbLangEn, RbLangAr: TNewRadioButton;
  RbThemeCoral, RbThemeBlue, RbThemeEmerald, RbThemeViolet: TNewRadioButton;

procedure SwatchCoralClick(Sender: TObject);
begin
  RbThemeCoral.Checked := True;
end;

procedure SwatchBlueClick(Sender: TObject);
begin
  RbThemeBlue.Checked := True;
end;

procedure SwatchEmeraldClick(Sender: TObject);
begin
  RbThemeEmerald.Checked := True;
end;

procedure SwatchVioletClick(Sender: TObject);
begin
  RbThemeViolet.Checked := True;
end;

function CreateColorSwatch(ParentCtrl: TWinControl; LeftPx, TopPx: Integer; ColorBGR: TColor; OnClickProc: TNotifyEvent): TBitmapImage;
var
  Img: TBitmapImage;
  W, H: Integer;
begin
  W := ScaleX(18);
  H := ScaleY(18);
  Img := TBitmapImage.Create(PrefsPage);
  Img.Parent := ParentCtrl;
  Img.Left := LeftPx;
  Img.Top := TopPx;
  Img.Width := W;
  Img.Height := H;
  Img.Cursor := crHand;
  Img.OnClick := OnClickProc;
  Img.Bitmap.Width := W;
  Img.Bitmap.Height := H;
  Img.Bitmap.Canvas.Brush.Color := ColorBGR;
  Img.Bitmap.Canvas.Pen.Color := $00403832;
  Img.Bitmap.Canvas.Rectangle(0, 0, W, H);
  Result := Img;
end;

procedure InitializeWizard;
var
  LblLang, LblTheme, LblNote: TNewStaticText;
  ParamLang, ParamAccent: String;
  Col2Left: Integer;
begin
  PrefsPage := CreateCustomPage(
    wpSelectDir,
    'Appearance & Language',
    'Choose your initial language and theme color before installing Vlapr.'
  );

  { --- Section 1: App Language --- }
  LblLang := TNewStaticText.Create(PrefsPage);
  LblLang.Parent := PrefsPage.Surface;
  LblLang.Left := 0;
  LblLang.Top := ScaleY(4);
  LblLang.Caption := 'App Language:';
  LblLang.Font.Style := [fsBold];

  LangPanel := TPanel.Create(PrefsPage);
  LangPanel.Parent := PrefsPage.Surface;
  LangPanel.Left := 0;
  LangPanel.Top := LblLang.Top + LblLang.Height + ScaleY(8);
  LangPanel.Width := PrefsPage.SurfaceWidth;
  LangPanel.Height := ScaleY(36);
  LangPanel.BevelOuter := bvNone;
  LangPanel.ParentColor := True;
  LangPanel.ParentBackground := True;

  Col2Left := ScaleX(195);

  RbLangEn := TNewRadioButton.Create(PrefsPage);
  RbLangEn.Parent := LangPanel;
  RbLangEn.Left := ScaleX(8);
  RbLangEn.Top := ScaleY(6);
  RbLangEn.Width := ScaleX(175);
  RbLangEn.Height := ScaleY(22);
  RbLangEn.Caption := 'English (Default)';

  RbLangAr := TNewRadioButton.Create(PrefsPage);
  RbLangAr.Parent := LangPanel;
  RbLangAr.Left := Col2Left;
  RbLangAr.Top := ScaleY(6);
  RbLangAr.Width := ScaleX(175);
  RbLangAr.Height := ScaleY(22);
  RbLangAr.Caption := 'العربية (Arabic)';

  { --- Section 2: Theme Color --- }
  LblTheme := TNewStaticText.Create(PrefsPage);
  LblTheme.Parent := PrefsPage.Surface;
  LblTheme.Left := 0;
  LblTheme.Top := LangPanel.Top + LangPanel.Height + ScaleY(18);
  LblTheme.Caption := 'Theme Color:';
  LblTheme.Font.Style := [fsBold];

  ThemePanel := TPanel.Create(PrefsPage);
  ThemePanel.Parent := PrefsPage.Surface;
  ThemePanel.Left := 0;
  ThemePanel.Top := LblTheme.Top + LblTheme.Height + ScaleY(8);
  ThemePanel.Width := PrefsPage.SurfaceWidth;
  ThemePanel.Height := ScaleY(86);
  ThemePanel.BevelOuter := bvNone;
  ThemePanel.ParentColor := True;
  ThemePanel.ParentBackground := True;

  { Row 1: Coral (Default) & Blue }
  CreateColorSwatch(ThemePanel, ScaleX(8), ScaleY(8), $00426EE8, @SwatchCoralClick);
  RbThemeCoral := TNewRadioButton.Create(PrefsPage);
  RbThemeCoral.Parent := ThemePanel;
  RbThemeCoral.Left := ScaleX(34);
  RbThemeCoral.Top := ScaleY(6);
  RbThemeCoral.Width := ScaleX(150);
  RbThemeCoral.Height := ScaleY(22);
  RbThemeCoral.Caption := 'Coral (Default)';

  CreateColorSwatch(ThemePanel, Col2Left, ScaleY(8), $00FF9A4C, @SwatchBlueClick);
  RbThemeBlue := TNewRadioButton.Create(PrefsPage);
  RbThemeBlue.Parent := ThemePanel;
  RbThemeBlue.Left := Col2Left + ScaleX(26);
  RbThemeBlue.Top := ScaleY(6);
  RbThemeBlue.Width := ScaleX(150);
  RbThemeBlue.Height := ScaleY(22);
  RbThemeBlue.Caption := 'Blue';

  { Row 2: Emerald & Violet }
  CreateColorSwatch(ThemePanel, ScaleX(8), ScaleY(46), $007EB334, @SwatchEmeraldClick);
  RbThemeEmerald := TNewRadioButton.Create(PrefsPage);
  RbThemeEmerald.Parent := ThemePanel;
  RbThemeEmerald.Left := ScaleX(34);
  RbThemeEmerald.Top := ScaleY(44);
  RbThemeEmerald.Width := ScaleX(150);
  RbThemeEmerald.Height := ScaleY(22);
  RbThemeEmerald.Caption := 'Emerald';

  CreateColorSwatch(ThemePanel, Col2Left, ScaleY(46), $00FF6B9B, @SwatchVioletClick);
  RbThemeViolet := TNewRadioButton.Create(PrefsPage);
  RbThemeViolet.Parent := ThemePanel;
  RbThemeViolet.Left := Col2Left + ScaleX(26);
  RbThemeViolet.Top := ScaleY(44);
  RbThemeViolet.Width := ScaleX(150);
  RbThemeViolet.Height := ScaleY(22);
  RbThemeViolet.Caption := 'Violet';

  { Subtle hint at bottom }
  LblNote := TNewStaticText.Create(PrefsPage);
  LblNote.Parent := PrefsPage.Surface;
  LblNote.Left := 0;
  LblNote.Top := ThemePanel.Top + ThemePanel.Height + ScaleY(14);
  LblNote.Width := PrefsPage.SurfaceWidth;
  LblNote.AutoSize := False;
  LblNote.WordWrap := True;
  LblNote.Height := ScaleY(36);
  LblNote.Caption := 'You can change the language or theme color anytime later in Vlapr Settings.';

  { Default selections (first option pre-selected: English + Coral; supports silent CLI params) }
  ParamLang := Lowercase(ExpandConstant('{param:VLAPR_LANG|en}'));
  if (ParamLang = 'ar') or (ParamLang = 'arabic') then
    RbLangAr.Checked := True
  else
    RbLangEn.Checked := True;

  ParamAccent := Lowercase(ExpandConstant('{param:VLAPR_ACCENT|coral}'));
  if ParamAccent = 'blue' then
    RbThemeBlue.Checked := True
  else if ParamAccent = 'emerald' then
    RbThemeEmerald.Checked := True
  else if ParamAccent = 'violet' then
    RbThemeViolet.Checked := True
  else
    RbThemeCoral.Checked := True;
end;

function ShouldRelaunchSilent: Boolean;
begin
  Result := ExpandConstant('{param:VLAPR_RELAUNCH|0}') = '1';
end;

function ShouldInitPrefs: Boolean;
begin
  { Skip overwriting user language/theme during silent auto-updates }
  Result := not ShouldRelaunchSilent;
end;

function GetSelectedLang(Param: String): String;
begin
  if (RbLangAr <> nil) and RbLangAr.Checked then
    Result := 'ar'
  else
    Result := 'en';
end;

function GetSelectedAccent(Param: String): String;
begin
  if (RbThemeBlue <> nil) and RbThemeBlue.Checked then
    Result := 'blue'
  else if (RbThemeEmerald <> nil) and RbThemeEmerald.Checked then
    Result := 'emerald'
  else if (RbThemeViolet <> nil) and RbThemeViolet.Checked then
    Result := 'violet'
  else
    Result := 'coral';
end;

function UpdateReadyMemo(Space, NewLine, MemoUserInfoInfo, MemoDirInfo, MemoTypeInfo,
  MemoComponentsInfo, MemoGroupInfo, MemoTasksInfo: String): String;
var
  S, LangLabel, ThemeLabel: String;
begin
  S := '';
  if MemoDirInfo <> '' then
    S := S + MemoDirInfo + NewLine + NewLine;

  if (RbLangAr <> nil) and RbLangAr.Checked then
    LangLabel := 'العربية (Arabic)'
  else
    LangLabel := 'English (Default)';

  if (RbThemeBlue <> nil) and RbThemeBlue.Checked then
    ThemeLabel := 'Blue'
  else if (RbThemeEmerald <> nil) and RbThemeEmerald.Checked then
    ThemeLabel := 'Emerald'
  else if (RbThemeViolet <> nil) and RbThemeViolet.Checked then
    ThemeLabel := 'Violet'
  else
    ThemeLabel := 'Coral (Default)';

  S := S + 'Initial preferences:' + NewLine;
  S := S + Space + 'App Language: ' + LangLabel + NewLine;
  S := S + Space + 'Theme Color: ' + ThemeLabel + NewLine + NewLine;

  if MemoTasksInfo <> '' then
    S := S + MemoTasksInfo;
  Result := S;
end;
