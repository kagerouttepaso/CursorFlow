Unicode true
RequestExecutionLevel user
ManifestDPIAware true
ManifestSupportedOS all
SetCompressor /SOLID zlib
!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

!define PRODUCT "CursorFlow"
!define PUBLISHER "kagerouttepaso"
!define WEBSITE "https://github.com/kagerouttepaso/CursorFlow"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define APP "CursorFlow.exe"
!define OWNER "CursorFlow.Owner"
Name "${PRODUCT} ${VERSION}"
OutFile "..\target\release\CursorFlow-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "FileDescription" "CursorFlow Setup"
VIAddVersionKey "ProductName" "CursorFlow"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "${PUBLISHER}"

!define MUI_ABORTWARNING
!define MUI_ICON "..\assets\CursorFlow.ico"
!define MUI_UNICON "..\assets\CursorFlow.ico"
!define MUI_COMPONENTSPAGE_TEXT_TOP "$(Location)"
!define MUI_COMPONENTSPAGE_SMALLDESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP}"
!define MUI_FINISHPAGE_RUN_TEXT "$(Launch)"
!define MUI_FINISHPAGE_TEXT "$(HowTo)"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "$(Remove)"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Japanese"

LangString Location ${LANG_JAPANESE} "このユーザー専用にインストールします。$\r$\n保存先　$INSTDIR"
LangString Location ${LANG_ENGLISH} "Install for the current user only.$\r$\nLocation: $INSTDIR"
LangString Launch ${LANG_JAPANESE} "CursorFlow を起動する"
LangString Launch ${LANG_ENGLISH} "Launch CursorFlow"
LangString HowTo ${LANG_JAPANESE} "CursorFlow をインストールしました。$\r$\n$\r$\n起動するとタスクトレイに常駐します。アイコンをダブルクリックすると、光の色や軌跡、マウスを振ったときの反応を調整できます。"
LangString HowTo ${LANG_ENGLISH} "CursorFlow is installed.$\r$\n$\r$\nDouble-click its tray icon to customize your trail, colors and shake sensitivity."
LangString Remove ${LANG_JAPANESE} "CursorFlow とショートカットを削除し、自動起動を解除します。プリセットなどの個人設定は残ります。"
LangString Remove ${LANG_ENGLISH} "Remove CursorFlow, its shortcut and startup entry. Your personal settings and presets will be kept."
LangString StartWithWindows ${LANG_JAPANESE} "Windows へのサインイン時に起動する"
LangString StartWithWindows ${LANG_ENGLISH} "Start when I sign in to Windows"
LangString MainHint ${LANG_JAPANESE} "アプリをインストールし、スタートメニューに追加します。"
LangString MainHint ${LANG_ENGLISH} "Install the app and create a Start menu shortcut."
LangString StartupHint ${LANG_JAPANESE} "サインインすると自動で起動し、タスクトレイに常駐します。"
LangString StartupHint ${LANG_ENGLISH} "Launch CursorFlow in the notification area when you sign in."
LangString InUse ${LANG_JAPANESE} "CursorFlow が起動しています。タスクトレイのアイコンを右クリックして「終了」を選び、再試行してください。"
LangString InUse ${LANG_ENGLISH} "CursorFlow is running. Right-click its tray icon, choose Exit and select Retry."
LangString WrongOS ${LANG_JAPANESE} "CursorFlow には 64 ビット版の Windows 10 以降が必要です。"
LangString WrongOS ${LANG_ENGLISH} "CursorFlow requires 64-bit Windows 10 or later."

; 同じユーザーの常駐版とポータブル版を強制終了しない。サイレント実行時は失敗を返す。
!macro CheckRunning
    check:
    FindWindow $0 "${OWNER}" "CursorFlow"
    ${If} $0 != 0
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(InUse)" /SD IDCANCEL IDRETRY check
        SetErrorLevel 2
        Quit
    ${EndIf}
!macroend

Section "CursorFlow" Main
    SectionIn RO
    !insertmacro CheckRunning
    SetOutPath "$INSTDIR"
    SetOverwrite on
    File "..\target\release\${APP}"
    File "..\THIRD-PARTY-NOTICES.txt"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${PRODUCT}.lnk" "$INSTDIR\${APP}"
    WriteRegStr HKCU "${ARP}" "DisplayName" "CursorFlow"
    WriteRegStr HKCU "${ARP}" "Publisher" "${PUBLISHER}"
    WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${ARP}" "URLInfoAbout" "${WEBSITE}"
    WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${ARP}" "DisplayIcon" "$INSTDIR\${APP},0"
    WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${ARP}" "NoModify" 1
    WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
    ; 更新時にチェックを外した場合、他のプログラムの登録は変更しない。
    ReadRegStr $0 HKCU "${RUN}" "${PRODUCT}"
    ${If} $0 == '"$INSTDIR\${APP}"'
        DeleteRegValue HKCU "${RUN}" "${PRODUCT}"
    ${EndIf}
SectionEnd

Section /o "$(StartWithWindows)" Startup
    WriteRegStr HKCU "${RUN}" "${PRODUCT}" '"$INSTDIR\${APP}"'
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${Main} "$(MainHint)"
    !insertmacro MUI_DESCRIPTION_TEXT ${Startup} "$(StartupHint)"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
    ${IfNot} ${RunningX64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "$(WrongOS)" /SD IDOK
        SetErrorLevel 2
        Quit
    ${EndIf}
    SetRegView 64
    SetShellVarContext current
    ; 更新時は前回の自動起動設定を引き継ぐ。
    ReadRegStr $0 HKCU "${RUN}" "${PRODUCT}"
    ${If} $0 == '"$INSTDIR\${APP}"'
        !insertmacro SelectSection ${Startup}
    ${EndIf}
FunctionEnd

Function un.onInit
    SetRegView 64
    SetShellVarContext current
FunctionEnd

Section "Uninstall"
    !insertmacro CheckRunning
    ReadRegStr $0 HKCU "${RUN}" "${PRODUCT}"
    ${If} $0 == '"$INSTDIR\${APP}"'
        DeleteRegValue HKCU "${RUN}" "${PRODUCT}"
    ${EndIf}
    Delete "$SMPROGRAMS\${PRODUCT}.lnk"
    DeleteRegKey HKCU "${ARP}"
    Delete "$INSTDIR\${APP}"
    Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
    Delete "$INSTDIR\Uninstall.exe"
    ; 利用者の設定と、インストーラーが置いていないファイルは残す。
    RMDir "$INSTDIR"
SectionEnd
