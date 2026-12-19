; Knife's NSIS installer hooks (bundle.windows.nsis.installerHooks in tauri.conf.json).

; The uninstaller's "Delete the application data" option removes the whole data
; folder. Servers created in the default location, and backups, live inside it, so
; ask before taking those too. Silent uninstalls keep the data.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} ${FileExists} "$APPDATA\${BUNDLEID}\servers\*.*"
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "Knife's data folder also holds the servers created in it, with their worlds and backups:$\r$\n$\r$\n$APPDATA\${BUNDLEID}$\r$\n$\r$\nDelete them too? Choose No to keep all of Knife's data." /SD IDNO IDYES +2
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
!macroend
