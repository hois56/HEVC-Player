# -*- coding: utf-8 -*-
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID zlib

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "WinVer.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"

!ifndef APP_NAME
    !define APP_NAME "HEVC 플레이어"
!endif
!ifndef APP_ID
    !define APP_ID "HEVCPlayer"
!endif
!define APP_KEY "Software\${APP_ID}"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP_ID}"
!define PROG_ID "${APP_ID}.Video"
!define APPLICATION_KEY "Software\Classes\Applications\${APP_ID}.exe"
; Previous installation identity, used only during upgrades.
!ifndef PREVIOUS_ID
    !define PREVIOUS_ID "HEVCPlayerRust"
    !define PREVIOUS_NAME "HEVC 플레이어 (Rust)"
!endif
!define PREVIOUS_EXE "HEVCPlayerRust.exe"
!define PREVIOUS_CLASS "Software\Classes\${PREVIOUS_ID}.Video"
!define PREVIOUS_APPLICATION "Software\Classes\Applications\${PREVIOUS_ID}.exe"
Var KeepPreviousAssociation
Var PreviousFolder
Var ManagedFolder

Name "${APP_NAME}"
OutFile "${OUTPUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\${APP_ID}"
InstallDirRegKey HKCU "${APP_KEY}" "InstallLocation"
BrandingText "${APP_NAME} ${APP_VERSION}"
VIProductVersion "${FILE_VERSION}"
VIAddVersionKey /LANG=1042 "ProductName" "${APP_NAME} 설치"
VIAddVersionKey /LANG=1042 "FileDescription" "${APP_NAME} 설치 프로그램"
VIAddVersionKey /LANG=1042 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1042 "FileVersion" "${FILE_VERSION}"
VIAddVersionKey /LANG=1042 "LegalCopyright" "HEVC Player"

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "${APP_NAME} 설치"
!define MUI_WELCOMEPAGE_TEXT "다양한 동영상 재생과 간단한 컷 편집을 지원합니다.$\r$\n$\r$\n구간 저장, 중간 삭제, 이어 붙이기를 사용할 수 있습니다. 코덱이나 저장 도구를 따로 설치할 필요가 없습니다.$\r$\n$\r$\n${APP_NAME} 프로그램이 실행 중이면 먼저 닫아 주세요."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "${APP_NAME} 설치 완료"
!define MUI_FINISHPAGE_TEXT "설치가 완료되었습니다.$\r$\n$\r$\n기본 동영상 앱으로 사용하려면 아래 항목을 체크한 뒤 Windows 설정에서 ${APP_NAME} 항목을 선택하세요."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "${APP_NAME} 실행"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "기본 동영상 앱으로 설정 (설정 열기)"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OpenDefaultApps
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "Korean"

!include "${PAYLOAD_INCLUDE}"

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "Windows 10 / 11 64비트에서 설치할 수 있습니다."
        SetErrorLevel 1
        Abort
    ${EndIf}
    ${IfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "Windows 10 이상에서 설치할 수 있습니다."
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetShellVarContext current
    SetRegView 64
    ; Serialize installers, including updates requested by two player windows.
    System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\${APP_ID}.Setup") p .r0 ?e'
    Pop $1
    ${If} $0 == 0
    ${OrIf} $1 == 183
        SetErrorLevel 2
        Abort
    ${EndIf}
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/UPDATE" $1
    IfErrors normal_install
    ; The player starts us just before it exits. Never replace a running
    ; copy, move an install, resurrect an uninstalled app or downgrade.
    StrCpy $2 240
wait_for_exit:
    ReadRegStr $0 HKCU "${APP_KEY}" "InstallLocation"
    StrCmp $0 "$INSTDIR" 0 skip_update
    IfFileExists "$INSTDIR\${APP_EXE}" 0 skip_update
    ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "DisplayVersion"
    StrCmp $0 "" skip_update
    ; Compare numeric versions first, then beta numbers. A stable release
    ; takes precedence over all betas of the same version.
    ${WordFind} "$0" "b" "+1" $3
    ${WordFind} "${APP_VERSION}" "b" "+1" $4
    ${VersionCompare} "$4" "$3" $1
    ${If} $1 == 0
        StrCmp $0 $3 skip_update
        StrCmp "${APP_VERSION}" $4 check_player_lock
        ${WordFind} "$0" "b" "+2" $3
        ${WordFind} "${APP_VERSION}" "b" "+2" $4
        ${VersionCompare} "$4" "$3" $1
    ${EndIf}
    StrCmp $1 "1" 0 skip_update
check_player_lock:
    ClearErrors
    FileOpen $0 "$INSTDIR\${APP_EXE}" a
    IfErrors retry_update
    FileClose $0
    Goto normal_install
retry_update:
    IntOp $2 $2 - 1
    StrCmp $2 0 skip_update
    Sleep 250
    Goto wait_for_exit
skip_update:
    SetErrorLevel 3
    Abort
normal_install:
    ClearErrors
FunctionEnd

Function DefaultAppsUri
    ${If} ${AtLeastWin11}
        Push "${DEFAULT_APPS_URI}"
    ${Else}
        Push "ms-settings:defaultapps"
    ${EndIf}
FunctionEnd

Function OpenDefaultApps
    Call DefaultAppsUri
    Pop $0
    ExecShell "open" "$0"
FunctionEnd

!macro RegisterVideoExtension EXT
    WriteRegStr HKCU "${APP_KEY}\Capabilities\FileAssociations" "${EXT}" "${PROG_ID}"
    WriteRegStr HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}" ""
    WriteRegStr HKCU "${APPLICATION_KEY}\SupportedTypes" "${EXT}" ""
!macroend

!macro UnregisterVideoExtension EXT
    DeleteRegValue HKCU "Software\Classes\${EXT}\OpenWithProgids" "${PROG_ID}"
    DeleteRegKey /ifempty HKCU "Software\Classes\${EXT}\OpenWithProgids"
    DeleteRegKey /ifempty HKCU "Software\Classes\${EXT}"
!macroend

; The previous uninstallers know which of their files they own, including
; files installed in a custom directory. _?= waits for removal in place.
!macro FindPrevious ID TITLE EXE MARKER DEST
    StrCpy ${DEST} ""
    ReadRegStr $0 HKCU "Software\${ID}" "InstallLocation"
    ${If} $0 != ""
    ${AndIf} ${FileExists} "$0\${MARKER}"
        ReadRegStr $1 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${ID}" "DisplayName"
        ReadRegStr $2 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\${ID}" "UninstallString"
        ${If} $1 != "${TITLE}"
        ${OrIf} $2 != '$\"$0\Uninstall.exe$\"'
            Goto previous_failed
        ${EndIf}
        IfFileExists "$0\${EXE}" 0 previous_failed
        ClearErrors
        FileOpen $1 "$0\${EXE}" a
        IfErrors previous_failed
        FileClose $1
        StrCpy ${DEST} "$0"
    ${EndIf}
!macroend

!macro RemovePrevious DIR EXE
    ${If} ${DIR} != ""
        StrCpy $0 "${DIR}"
        ClearErrors
        ExecWait '"$0\Uninstall.exe" /S _?=$0' $2
        IfErrors previous_failed
        ${If} $2 != 0
        ${OrIf} ${FileExists} "$0\${EXE}"
            Goto previous_failed
        ${EndIf}
        Delete "$0\Uninstall.exe"
        RMDir "$0"
    ${EndIf}
!macroend

Section "${APP_NAME}"
    ; Preserve shell choices that still point at the old application ID.
    ReadRegStr $KeepPreviousAssociation HKCU "${PREVIOUS_CLASS}\shell\open\command" ""
    !insertmacro FindPrevious "${PREVIOUS_ID}" "${PREVIOUS_NAME}" "${PREVIOUS_EXE}" "${PREVIOUS_EXE}" $PreviousFolder
    !insertmacro FindPrevious "${APP_ID}" "${APP_NAME}" "${APP_EXE}" "HEVCPlayer.runtimeconfig.json" $ManagedFolder
    !insertmacro RemovePrevious $PreviousFolder "${PREVIOUS_EXE}"
    !insertmacro RemovePrevious $ManagedFolder "${APP_EXE}"
    Goto install_player
previous_failed:
    MessageBox MB_OK|MB_ICONSTOP "이전 플레이어를 닫고 다시 설치해 주세요. 문제가 계속되면 Windows 설치된 앱에서 이전 플레이어를 제거한 뒤 다시 시도해 주세요." /SD IDOK
    SetErrorLevel 1
    Abort
install_player:
    SetOverwrite on
    !insertmacro InstallPayload
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_KEY}\Capabilities" "ApplicationName" "${APP_NAME}"
    WriteRegStr HKCU "${APP_KEY}\Capabilities" "ApplicationDescription" "HEVC, H.264, AVI, MP4, MKV, MPEG, WMV 등 다양한 동영상을 재생합니다."
    WriteRegStr HKCU "${APP_KEY}\Capabilities" "ApplicationIcon" '$\"$INSTDIR\${APP_EXE}$\",0'
    WriteRegStr HKCU "Software\RegisteredApplications" "${APP_NAME}" "${APP_KEY}\Capabilities"
    WriteRegStr HKCU "Software\Classes\${PROG_ID}" "" "동영상"
    WriteRegStr HKCU "Software\Classes\${PROG_ID}" "FriendlyTypeName" "동영상"
    WriteRegStr HKCU "Software\Classes\${PROG_ID}\DefaultIcon" "" '$\"$INSTDIR\${APP_EXE}$\",0'
    WriteRegStr HKCU "Software\Classes\${PROG_ID}\shell\open\command" "" '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
    WriteRegStr HKCU "${APPLICATION_KEY}" "FriendlyAppName" "${APP_NAME}"
    WriteRegStr HKCU "${APPLICATION_KEY}\shell\open\command" "" '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
    ${If} $KeepPreviousAssociation != ""
        WriteRegStr HKCU "${PREVIOUS_CLASS}" "" "동영상"
        WriteRegStr HKCU "${PREVIOUS_CLASS}\DefaultIcon" "" '$\"$INSTDIR\${APP_EXE}$\",0'
        WriteRegStr HKCU "${PREVIOUS_CLASS}\shell\open\command" "" '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
        WriteRegStr HKCU "${PREVIOUS_APPLICATION}" "FriendlyAppName" "${APP_NAME}"
        WriteRegStr HKCU "${PREVIOUS_APPLICATION}" "NoOpenWith" ""
        WriteRegStr HKCU "${PREVIOUS_APPLICATION}\shell\open\command" "" '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
    ${EndIf}
    !insertmacro ForEachVideoExtension RegisterVideoExtension

    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    Call DefaultAppsUri
    Pop $0
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\기본 동영상 앱 설정.lnk" "$WINDIR\explorer.exe" "$0"

    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "HEVC Player"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" '$\"$INSTDIR\${APP_EXE}$\",0'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '$\"$INSTDIR\Uninstall.exe$\" /S'
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" ${INSTALL_SIZE_KB}
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
    System::Call 'shell32::SHChangeNotify(i 0x00002000, i 0x0005, w "$INSTDIR\${APP_EXE}", p 0)'
    System::Call 'shell32::SHChangeNotify(i 0x00002000, i 0x0005, w "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk", p 0)'
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Function un.onInit
    SetShellVarContext current
    SetRegView 64
FunctionEnd

Section "Uninstall"
    ; Remove only files supplied by this installer. Unrelated files in a custom
    ; install folder and the user's saved playback preferences are preserved.
    !insertmacro RemovePayload
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\기본 동영상 앱 설정.lnk"
    RMDir "$SMPROGRAMS\${APP_NAME}"
    !insertmacro ForEachVideoExtension UnregisterVideoExtension
    DeleteRegKey HKCU "Software\Classes\${PROG_ID}"
    DeleteRegKey HKCU "${APPLICATION_KEY}"
    ReadRegStr $0 HKCU "${PREVIOUS_CLASS}\shell\open\command" ""
    ${If} $0 == '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
        DeleteRegKey HKCU "${PREVIOUS_CLASS}"
    ${EndIf}
    ReadRegStr $0 HKCU "${PREVIOUS_APPLICATION}\shell\open\command" ""
    ${If} $0 == '$\"$INSTDIR\${APP_EXE}$\" $\"%1$\"'
        DeleteRegKey HKCU "${PREVIOUS_APPLICATION}"
    ${EndIf}
    DeleteRegValue HKCU "Software\RegisteredApplications" "${APP_NAME}"
    DeleteRegKey HKCU "${APP_KEY}"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
