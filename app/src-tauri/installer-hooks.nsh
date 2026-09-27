; "Open in Hylla" shell verbs for folders, folder backgrounds, and drives.
; HKCU matches installer currentUser scope. %V = clicked path.
; NoWorkingDirectory keeps Explorer from overriding %V (System32 on Drive).
; MAINBINARYNAME is Tauri's installer define, so the verb follows mainBinaryName.
; The key name is Hylla's own: sharing another app's key would overwrite its
; verb on install and delete it on uninstall.

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "Software\Classes\Directory\shell\OpenInHylla" "" "Open in ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Directory\shell\OpenInHylla" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr HKCU "Software\Classes\Directory\shell\OpenInHylla" "NoWorkingDirectory" ""
  WriteRegStr HKCU "Software\Classes\Directory\shell\OpenInHylla\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'

  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\OpenInHylla" "" "Open in ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\OpenInHylla" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\OpenInHylla" "NoWorkingDirectory" ""
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\OpenInHylla\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'

  WriteRegStr HKCU "Software\Classes\Drive\shell\OpenInHylla" "" "Open in ${PRODUCTNAME}"
  WriteRegStr HKCU "Software\Classes\Drive\shell\OpenInHylla" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr HKCU "Software\Classes\Drive\shell\OpenInHylla" "NoWorkingDirectory" ""
  WriteRegStr HKCU "Software\Classes\Drive\shell\OpenInHylla\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V"'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKCU "Software\Classes\Directory\shell\OpenInHylla"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\OpenInHylla"
  DeleteRegKey HKCU "Software\Classes\Drive\shell\OpenInHylla"
!macroend
