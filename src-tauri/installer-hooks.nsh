; Removes the previous version's tools before new ones are copied, so that a
; reinstall always ends with exactly the tools in this installer. FFmpeg's DLL
; names change with its version, so overwriting alone would also leave old ones.
; https://github.com/tauri-apps/tauri/issues/15134
!macro NSIS_HOOK_PREINSTALL
  ; Only inside an existing YTMusic folder: someone may pick a folder of their own.
  IfFileExists "$INSTDIR\ytmusic.exe" 0 ytm_tools_gone
  StrCpy $R9 0
  ytm_remove_tools:
    RMDir /r "$INSTDIR\tools"
    IfFileExists "$INSTDIR\tools\*.*" 0 ytm_tools_gone
    ; Closing the app ends its tools, but Windows frees the files a moment later.
    IntOp $R9 $R9 + 1
    Sleep 500
    IntCmp $R9 10 0 ytm_remove_tools 0
    MessageBox MB_OK|MB_ICONSTOP "The old files in $INSTDIR\tools are still in use after 5 seconds, so nothing was changed. Close YTMusic, or restart Windows, and run this installer again." /SD IDOK
    SetErrorLevel 2
    Quit
  ytm_tools_gone:
!macroend
