; NSIS hooks for Cast's installer (Tauri 2 bundler, see tauri.installer.conf.json). Tested on the CI
; runner by .github/release/test-installer.ps1.
;
; Tauri's template already: installs per user, closes a running CastApp.exe, and on uninstall removes
; the shortcuts and the "start with Windows" entry (HKCU ...\Run, value "Cast").
; %APPDATA%\Cast (presets, mic profiles) is never touched. Tauri's "Delete the application data" box
; only covers folders named after the bundle identifier (app.cast.mic: window state, WebView2 data).

; Inserted after Tauri's pages and variables are declared, before the languages, which is the only
; place a function that uses them can go.
!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_CUSTOMFUNCTION_GUIINIT CastGuiInit
  Function CastGuiInit
    ; Upgrading (or downgrading) over an installed Cast: preselect "Do not uninstall". Installing in
    ; place keeps shortcuts, taskbar pins and "start with Windows", in one click fewer.
    ; For the same version the second option is "Uninstall Cast", so leave the default alone.
    ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $ExistingVersion != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
      Pop $VersionCompareResult
      ${If} $VersionCompareResult <> 0
        StrCpy $ReinstallPageCheck 2
        ; If the user still picks "Uninstall before installing", the old uninstaller is our child
        ; and inherits this, so it can tell an upgrade from a real uninstall.
        System::Call 'kernel32::SetEnvironmentVariable(t "CAST_UPGRADE", t "1")'
      ${EndIf}
    ${EndIf}
  FunctionEnd
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; The template only closes CastApp.exe; a running cast.exe would lock its file and stop the setup.
  !insertmacro CheckIfAppIsRunning "$INSTDIR\cast.exe" "Cast (cast.exe)"
  ; Files older versions installed under names we no longer use.
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
!macroend

; VB-CABLE is not bundled (we have not asked for written permission), so tell new users that the app
; offers it. Not on upgrades, and not in silent (/S), passive (/P) or update (/UPDATE) installs.
!macro NSIS_HOOK_POSTINSTALL
  ReadEnvStr $0 CAST_UPGRADE
  ${IfNot} ${Silent}
  ${AndIf} $PassiveMode <> 1
  ${AndIf} $UpdateMode <> 1
  ${AndIf} $OldMainBinaryName == ""
  ${AndIf} $0 == ""
    MessageBox MB_OK|MB_ICONINFORMATION "Other apps hear Cast through VB-CABLE, a free virtual cable (donationware by VB-Audio). This setup does not include it.$\r$\n$\r$\nIf you don't have it yet, Cast offers to install it when you first start it. After that, pick $\"CABLE Output$\" as the microphone in Discord, OBS or your game."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ReadEnvStr $0 CAST_UPGRADE
  ${If} $0 == "1"
    StrCpy $UpdateMode 1 ; keeps the shortcuts and the "start with Windows" entry
  ${EndIf}
  !insertmacro CheckIfAppIsRunning "$INSTDIR\cast.exe" "Cast (cast.exe)"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Windows keeps the Task Manager on/off choice for a startup entry separately. Left behind as
  ; "off", it would silently block "start with Windows" after a later reinstall.
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "Cast"
  ${EndIf}
!macroend
