; NSIS hooks for Cast's installer (Tauri 2 bundler, see tauri.installer.conf.json).
;
; VB-CABLE is not bundled yet (VB-Audio hasn't agreed to it). After the files are copied, point
; the user at it instead. Silent installs (/S) skip the question.
!macro NSIS_HOOK_POSTINSTALL
  IfSilent cast_vbcable_done
  MessageBox MB_YESNO|MB_ICONINFORMATION "Cast sends your cleaned-up voice to a virtual microphone, VB-CABLE (free donationware by VB-Audio). This setup does not install it.$\r$\n$\r$\nIf you don't have VB-CABLE yet: download it, run its setup as administrator and restart. In Discord or OBS, pick $\"CABLE Output$\" as the microphone. Details: docs\VBCABLE.md in the Cast folder.$\r$\n$\r$\nOpen the VB-CABLE download page now?" IDNO cast_vbcable_done
  ExecShell "open" "https://vb-audio.com/Cable/"
  cast_vbcable_done:
!macroend

; The uninstaller removes the program folder only. It never touches %APPDATA%\Cast (presets and
; mic profiles); Tauri's optional "delete app data" box only covers folders named after the
; bundle identifier (app.cast.mic).
