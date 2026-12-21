Unicode true
RequestExecutionLevel user
ManifestDPIAware true
AllowSkipFiles off
SetCompressor /SOLID lzma
SetDateSave off
!include "MUI2.nsh"
!include "x64.nsh"
!include "nsDialogs.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"

!define TITLE "Telegram 资源台"
!define DEST "$LOCALAPPDATA\Programs\TelegramEnhance"
!define PROFILE_BASE "$LOCALAPPDATA\TelegramEnhance"
!define /math UTF8_CAPACITY ${NSIS_MAX_STRLEN} * 4
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\TelegramEnhance"
!define WEBVIEW_KEY "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${TITLE}"
OutFile "target\windows\TelegramEnhance_${VERSION}_x64-setup.exe"
InstallDir "${DEST}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${TITLE}"
VIAddVersionKey "FileDescription" "${TITLE} 安装程序"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "TelegramEnhance contributors"

!define MUI_ICON "icons\icon.ico"
!define MUI_UNICON "icons\icon.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "安装 ${TITLE} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "仅为当前用户安装，并在桌面和开始菜单创建快捷方式。$\r$\n$\r$\n如果资源台已在运行，请先从侧栏或系统托盘退出。安装与更新不会删除原有账号、任务或下载文件。"
!insertmacro MUI_PAGE_WELCOME
Page custom SelectProfile
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\TelegramEnhance.exe"
!define MUI_FINISHPAGE_RUN_TEXT "启动 ${TITLE}"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "将删除程序和快捷方式。保留本机登录、设置、任务、断点及下载文件。请先从侧栏或系统托盘退出资源台。"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Var ProfileDir
Var ProfileLabel

!macro CheckStopped
  ${If} ${FileExists} "$INSTDIR\TelegramEnhance.exe"
    ; OPEN_EXISTING, no truncation. Never kill a running downloader.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\TelegramEnhance.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
    ${If} $0 == -1
      MessageBox MB_ICONSTOP|MB_OK "资源台仍在运行或无法更新。请先退出应用，再重试。" /SD IDOK
      Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP|MB_OK "请在 Windows x64 上运行此安装包。" /SD IDOK
    Abort
  ${EndIf}
  SetShellVarContext current
  StrCpy $INSTDIR "${DEST}"
  ${If} ${FileExists} "$INSTDIR\*.*"
  ${AndIfNot} ${FileExists} "$INSTDIR\installed.flag"
    MessageBox MB_ICONSTOP|MB_OK "安装目录中已有其他文件。请先检查 $INSTDIR。" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Function SelectProfile
  ; Never silently switch an existing installation to a different account.
  ${If} ${FileExists} "${PROFILE_BASE}\profile.txt"
  ${OrIf} ${FileExists} "${PROFILE_BASE}\data\workspace.redb"
    Abort
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "账号与下载记录" "首次使用可直接安装。"
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 38u "已有资源台数据？选择包含 workspace.redb 的文件夹，即可沿用这台电脑上的登录、订阅和断点。程序将直接使用这个文件夹，请保留它。"
  Pop $0
  ${NSD_CreateButton} 0 44u 126u 18u "选择已有数据目录…"
  Pop $0
  ${NSD_OnClick} $0 PickProfile
  ${NSD_CreateButton} 136u 44u 98u 18u "使用默认目录"
  Pop $0
  ${NSD_OnClick} $0 DefaultProfile
  ${NSD_CreateLabel} 0 78u 100% 49u ""
  Pop $ProfileLabel
  Call ShowProfile
  nsDialogs::Show
FunctionEnd

Function ShowProfile
  ${If} $ProfileDir == ""
    ${NSD_SetText} $ProfileLabel "默认数据目录$\r$\n${PROFILE_BASE}\data"
  ${Else}
    ${NSD_SetText} $ProfileLabel "沿用已有数据目录$\r$\n$ProfileDir"
  ${EndIf}
FunctionEnd

Function DefaultProfile
  Pop $0
  StrCpy $ProfileDir ""
  Call ShowProfile
FunctionEnd

Function PickProfile
  Pop $0
  nsDialogs::SelectFolderDialog "选择已有资源台数据目录" "$EXEDIR"
  Pop $0
  ${If} $0 == error
    Return
  ${EndIf}
  ${IfNot} ${FileExists} "$0\workspace.redb"
    MessageBox MB_OK|MB_ICONEXCLAMATION "这里没有 workspace.redb。请选择包含该文件的资源台数据目录。"
    Return
  ${EndIf}
  StrCpy $ProfileDir $0
  Call ShowProfile
FunctionEnd

Function SaveProfile
  ${If} $ProfileDir == ""
    Return
  ${EndIf}
  ; Store only the selected absolute path, UTF-8 without a trailing NUL.
  ; Rename will fail if another installer already wrote a profile pointer.
  CreateDirectory "${PROFILE_BASE}"
  ClearErrors
  GetTempFileName $1 "${PROFILE_BASE}"
  IfErrors profileError
  FileOpen $2 "$1" w
  IfErrors profileCleanup
  System::Alloc ${UTF8_CAPACITY}
  Pop $3
  ${If} $3 == 0
    FileClose $2
    Goto profileCleanup
  ${EndIf}
  System::Call 'kernel32::WideCharToMultiByte(i 65001, i 0, w "$ProfileDir", i -1, p r3, i ${UTF8_CAPACITY}, p 0, p 0) i.r4'
  ${If} $4 <= 1
    System::Free $3
    FileClose $2
    Goto profileCleanup
  ${EndIf}
  IntOp $4 $4 - 1
  System::Call 'kernel32::WriteFile(p r2, p r3, i r4, *i .r5, p 0) i.r6'
  System::Free $3
  FileClose $2
  ${If} $6 <> 0
  ${AndIf} $4 == $5
    ClearErrors
    Rename "$1" "${PROFILE_BASE}\profile.txt"
    IfErrors profileCleanup
    Return
  ${EndIf}
  profileCleanup:
    Delete "$1"
  profileError:
    MessageBox MB_OK|MB_ICONSTOP "无法写入所选数据目录的路径，请检查当前用户的文件权限。" /SD IDOK
    Abort
FunctionEnd

; Per-machine WebView2 uses the 32-bit registry view on Windows x64.
Function DetectWebView
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW_KEY}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW_KEY}" "pv"
  ${EndIf}
  ${If} $0 == "0.0.0.0"
    StrCpy $0 ""
  ${EndIf}
  SetRegView 64
FunctionEnd

; Windows desktop notifications use the AppUserModelID on the Start menu link.
!macro AppShortcut link
  CreateShortcut "${link}" "$INSTDIR\TelegramEnhance.exe"
  System::Call 'shell32::SHGetPropertyStoreFromParsingName(w "${link}", p 0, i 2, g "${IID_IPropertyStore}", *p .r1) i.r0'
  ${If} $0 == 0
    System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r2'
    System::Call '*(&w${NSIS_MAX_STRLEN} "${APP_ID}")p.r3'
    System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_LPWSTR},,r3)p.r4'
    ${IPropertyStore::SetValue} $1 '($2,$4).r0'
    ${If} $0 == 0
      ${IPropertyStore::Commit} $1 '().r0'
    ${EndIf}
    System::Free $4
    System::Free $3
    System::Free $2
    ${IUnknown::Release} $1 ""
  ${EndIf}
  ${If} $0 != 0
    DetailPrint "无法为 ${link} 设置通知标识。"
  ${EndIf}
!macroend

Section "安装"
  !insertmacro CheckStopped
  Call DetectWebView
  ${If} $0 == ""
    MessageBox MB_YESNO|MB_ICONQUESTION "资源台需要 Microsoft Edge WebView2 运行时。现在通过微软安装程序联网安装吗？" /SD IDNO IDYES installWebView
    Abort
    installWebView:
    InitPluginsDir
    File "/oname=$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" "target\windows\MicrosoftEdgeWebview2Setup.exe"
    ExecWait '"$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $1
    Call DetectWebView
    ${If} $0 == ""
      MessageBox MB_ICONSTOP|MB_OK "未能安装 WebView2。请检查网络连接，或先安装 Microsoft WebView2 运行时再重试。" /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}

  SetOutPath "$INSTDIR"
  ClearErrors
  FileOpen $0 "$INSTDIR\installed.flag" w
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "无法在安装目录写入标记，请检查当前用户的文件权限。" /SD IDOK
    Abort
  ${EndIf}
  FileWrite $0 "TelegramEnhance"
  FileClose $0
  File /oname=TelegramEnhance.exe "target\release\telegram-enhance.exe"
  File "native\tdjson.dll"
  !ifdef WEBVIEW2_LOADER
    File "target\release\WebView2Loader.dll"
  !endif
  File /oname=LICENSE.txt "LICENSE"
  File /oname=LICENSE-prebuilt-tdlib.txt "native\LICENSE"
  File "NOTICE.md"
  File "README.md"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  Call SaveProfile
  !insertmacro AppShortcut "$SMPROGRAMS\${TITLE}.lnk"
  !insertmacro AppShortcut "$DESKTOP\${TITLE}.lnk"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${TITLE}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "TelegramEnhance"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\TelegramEnhance.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Function un.onInit
  SetShellVarContext current
  SetRegView 64
  ${If} $INSTDIR != "${DEST}"
  ${OrIfNot} ${FileExists} "$INSTDIR\installed.flag"
    MessageBox MB_ICONSTOP|MB_OK "请从已安装的资源台目录运行卸载程序。" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro CheckStopped
  ; Only remove the startup entry for this installation.
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TelegramEnhance"
  ${If} $0 == '"$INSTDIR\TelegramEnhance.exe" --tray'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "TelegramEnhance"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "TelegramEnhance"
  ${EndIf}
  Delete "$SMPROGRAMS\${TITLE}.lnk"
  Delete "$DESKTOP\${TITLE}.lnk"
  Delete "$INSTDIR\TelegramEnhance.exe"
  Delete "$INSTDIR\tdjson.dll"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\LICENSE-prebuilt-tdlib.txt"
  Delete "$INSTDIR\NOTICE.md"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\installed.flag"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
