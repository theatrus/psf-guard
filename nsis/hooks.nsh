; NSIS installer hooks for PSF Guard (Tauri v2 `bundle.windows.nsis.installerHooks`).
;
; The Windows bundle ships `psf-guard-cli.exe` next to the GUI app. These
; hooks add the install directory to the per-user PATH so `psf-guard-cli`
; runs from any terminal. They also register Studio's links and shortcut.
;
; We edit HKCU\Environment (the *user* PATH) because Tauri's default NSIS
; installMode is per-user: no elevation needed, the user PATH is short (so the
; NSIS_MAX_STRLEN=1024 limit is not a concern in practice), and uninstall cleanly
; reverts only this user's environment. A WM_WININICHANGE broadcast makes newly
; launched shells pick up the change without a logout.
;
; Tauri includes this file at global scope before the sections, so the StrFunc
; function instances and the WinMessages/LogicLib helpers below are available to
; the macros, which Tauri inserts inside the (un)install sections.

!include "StrFunc.nsh"
!include "LogicLib.nsh"
!include "WinMessages.nsh"
!include "nsDialogs.nsh"

!define PSF_SETUP_TITLE "PSF Guard and PSF Studio setup"
Caption "${PSF_SETUP_TITLE}"
!define MUI_WELCOMEPAGE_TITLE "${PSF_SETUP_TITLE}"
!define MUI_WELCOMEPAGE_TEXT "This setup installs PSF Guard and PSF Studio.$\r$\n$\r$\nClick Next to continue."

!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_FINISHPAGE_TEXT "PSF Guard and PSF Studio are installed. Choose which apps to open, then click Finish."
  !define MUI_PAGE_CUSTOMFUNCTION_SHOW ShowStudioLaunchOption
  !define MUI_PAGE_CUSTOMFUNCTION_LEAVE OpenStudioIfSelected
  !undef MUI_FINISHPAGE_SHOWREADME_TEXT
  !define MUI_FINISHPAGE_SHOWREADME_TEXT "Create desktop shortcuts for both apps"
  !undef MUI_FINISHPAGE_SHOWREADME_FUNCTION
  !define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreatePSFDesktopShortcuts

  Function CreatePSFDesktopShortcuts
    Call CreateOrUpdateDesktopShortcut
    ${If} $UpdateMode <> 1
    ${AndIf} $NoShortcutMode <> 1
    ${AndIf} ${FileExists} "$INSTDIR\psf-studio.exe"
    ${AndIfNot} ${FileExists} "$DESKTOP\PSF Studio.lnk"
      SetOutPath "$INSTDIR"
      CreateShortCut "$DESKTOP\PSF Studio.lnk" "$INSTDIR\psf-studio.exe"
    ${EndIf}
  FunctionEnd
!macroend

Var StudioFinishCheckbox

Function ShowStudioLaunchOption
  StrCpy $StudioFinishCheckbox ""
  ${IfNot} ${RebootFlag}
  ${AndIf} ${FileExists} "$INSTDIR\psf-studio.exe"
    ; Align with Modern UI's Run and desktop shortcut checkboxes at 90u and 110u.
    ${NSD_CreateCheckbox} 120u 130u 195u 10u "Open PSF Studio"
    Pop $StudioFinishCheckbox
    SetCtlColors $StudioFinishCheckbox 000000 FFFFFF
  ${EndIf}
FunctionEnd

Function OpenStudioIfSelected
  Push $0
  ${If} $StudioFinishCheckbox != ""
    ${NSD_GetState} $StudioFinishCheckbox $0
    ${If} $0 = ${BST_CHECKED}
      nsis_tauri_utils::RunAsUser "$INSTDIR\psf-studio.exe" ""
    ${EndIf}
  ${EndIf}
  Pop $0
FunctionEnd

; Instantiate the StrFunc helpers we use, in both installer and uninstaller
; flavors (the "Un" variants are required from uninstall sections).
${StrStr}
${UnStrRep}

!macro NSIS_HOOK_POSTINSTALL
  Push $0
  Push $1
  ReadRegStr $0 HKCU "Environment" "Path"
  ; Only append when the install dir isn't already on PATH (idempotent across
  ; reinstalls/upgrades).
  ${StrStr} $1 "$0" "$INSTDIR"
  ${If} $1 == ""
    ${If} $0 == ""
      WriteRegExpandStr HKCU "Environment" "Path" "$INSTDIR"
    ${Else}
      WriteRegExpandStr HKCU "Environment" "Path" "$0;$INSTDIR"
    ${EndIf}
    SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
  ${EndIf}
  Pop $1
  Pop $0

  WriteRegStr SHCTX "Software\Classes\psf-studio" "" "URL:PSF Studio"
  WriteRegStr SHCTX "Software\Classes\psf-studio" "URL Protocol" ""
  WriteRegStr SHCTX "Software\Classes\psf-studio\shell\open\command" "" '$\"$INSTDIR\psf-studio.exe$\" --open-link $\"%1$\"'
  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS\${PRODUCTNAME}"
  CreateShortCut "$SMPROGRAMS\${PRODUCTNAME}\PSF Studio.lnk" "$INSTDIR\psf-studio.exe"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Push $0
  Push $1
  ReadRegStr $0 HKCU "Environment" "Path"
  ; Strip our entry in whichever position it sits (middle/leading/trailing/only).
  ${UnStrRep} $1 "$0" ";$INSTDIR" ""
  ${UnStrRep} $1 "$1" "$INSTDIR;" ""
  ${UnStrRep} $1 "$1" "$INSTDIR" ""
  WriteRegExpandStr HKCU "Environment" "Path" "$1"
  SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000

  ReadRegStr $0 SHCTX "Software\Classes\psf-studio\shell\open\command" ""
  ${If} $0 == '$\"$INSTDIR\psf-studio.exe$\" --open-link $\"%1$\"'
    DeleteRegKey SHCTX "Software\Classes\psf-studio"
  ${EndIf}
  !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}\PSF Studio.lnk" "$INSTDIR\psf-studio.exe"
  Pop $0
  ${If} $0 = 1
    Delete "$SMPROGRAMS\${PRODUCTNAME}\PSF Studio.lnk"
    RMDir "$SMPROGRAMS\${PRODUCTNAME}"
  ${EndIf}
  ${If} $UpdateMode <> 1
    !insertmacro IsShortcutTarget "$DESKTOP\PSF Studio.lnk" "$INSTDIR\psf-studio.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$DESKTOP\PSF Studio.lnk"
      Delete "$DESKTOP\PSF Studio.lnk"
    ${EndIf}
  ${EndIf}
  Pop $1
  Pop $0
!macroend
