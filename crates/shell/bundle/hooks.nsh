; Installer hooks of the CEF build (Tauri's NSIS template includes this file
; and calls the NSIS_HOOK_* macros). Three jobs:
;
; 1. Take over the Electron build's per-user install, the way electron-updater
;    starts this installer after "Restart & Install":
;      SeuOffice-Setup-<v>.exe --updated --force-run
;    (/S added only for a silent update, apps/shell/src/main/updater.ts). An
;    update shows only its progress page (.onGUIInit below).
;    The Electron install is the HKCU Uninstall key whose DisplayName starts
;    with the product name and that is not Tauri's own (Uninstall\SeuOffice);
;    its folder is HKCU\Software\<that key>\InstallLocation. This installs into
;    the same folder, so the ProgIds' open commands, the Start menu and the CLI
;    keep their paths (decision 0029 (a), proto/cef/src-tauri/windows/hooks.nsh).
;
; 2. Keep the previous version until the new one has started (the migration
;    test's rollback, docs/seuoffice/3단계-넘어가기-시험.md 4.4). The previous
;    folder is renamed to <folder>.previous before anything is written; after
;    the install an update starts the new app and waits for its start mark
;    (userData\shell-started.txt with this version, written by
;    crates/shell/src/host/os.rs). No mark in time: the new files go, the
;    previous folder comes back and is started. An installer that is killed
;    leaves a RunOnce entry (a script in %LOCALAPPDATA%) that puts the
;    previous folder back at the next sign-in unless the install finished.
;    When the previous folder cannot be set aside whole (a file in it is
;    held open) within a few tries, the install stops before writing
;    anything and the installed version stays; an update starts it again
;    without waiting for anyone to answer.
;
; 3. What the Electron build's build/installer.nsh registered besides the
;    associations Tauri writes: the per-type icons, Explorer's New menu for
;    docx/xlsx/pptx, the Open-With-only ProgIds, Default apps' capabilities,
;    and the seuoffice command on the user's PATH. Same names and values, so an
;    install over the Electron one changes nothing a user set.
;
; %APPDATA%\seuoffice (userData) is never touched here.

!define SEUOFFICE_UNINSTALL_ROOT "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define SEUOFFICE_UNINSTALL_KEY "${SEUOFFICE_UNINSTALL_ROOT}\${PRODUCTNAME}"
!define SEUOFFICE_CAPABILITIES_KEY "Software\seuoffice\Capabilities"
!define SEUOFFICE_RUNONCE "Software\Microsoft\Windows\CurrentVersion\RunOnce"
!define SEUOFFICE_RESTORE_VALUE "SeuOfficeRestorePrevious"
!define SEUOFFICE_COMPLETE_MARK ".seuoffice-install-complete"
!define SEUOFFICE_ATTEMPT_PREFIX ".seuoffice-install-attempt-"
!define SEUOFFICE_START_MARK "$APPDATA\seuoffice\shell-started.txt"
; how long an update waits for the new app's start mark, in half seconds
!define SEUOFFICE_START_WAIT 180
!define SEUOFFICE_PATH_MAX 7900
; how long an update waits for the app that started it to finish quitting
; before it asks about it, in half seconds
!define SEUOFFICE_CLOSE_WAIT 60
; a file held for a moment (a scan) lets the folder go after a few tries, a second apart
!define SEUOFFICE_SET_ASIDE_TRIES 10
; how long an update that keeps the installed version shows why, in milliseconds
!define SEUOFFICE_KEEP_NOTICE_MS 10000
; RunOnce takes 260 characters at most: the entry runs this script
!define SEUOFFICE_RESTORE_SCRIPT "$LOCALAPPDATA\seuoffice-restore-previous.cmd"
!define SEUOFFICE_UNINSTALL_BACKUP "$LOCALAPPDATA\seuoffice-uninstall-previous.reg"
!define SEUOFFICE_UNINSTALL_PENDING "$LOCALAPPDATA\seuoffice-uninstall-previous.reg.pending"
!define SEUOFFICE_UNINSTALL_PENDING_TMP "$LOCALAPPDATA\seuoffice-uninstall-previous.reg.pending.tmp"
; the updater's cache (app-update.yml's updaterCacheDirName): the next update
; copies the blocks it already has from the installer kept here
!define SEUOFFICE_UPDATER_CACHE "$LOCALAPPDATA\seuoffice-updater"

; Each file compressed on its own (zlib, NSIS's default), not one solid LZMA
; stream (Tauri's default): an unchanged file then keeps its bytes from one
; release to the next, so the block-map download copies it instead of
; fetching it again. windows.conf.json turns compression off ("none") for the
; template's head, where SetCompressor would have to be; it comes back here,
; before any file of the app.
SetCompress auto

!include TextFunc.nsh
!include WinMessages.nsh

Var SeuOfficeOldKey
Var SeuOfficePrevious
Var SeuOfficeHadUninstall
Var SeuOfficeAttempt

; ---- an update shows only its progress ----

Var SeuOfficeUpdated
Var SeuOfficePagesUpdateMode

; Whether the installer's arguments hold ARG as a whole argument, matched with
; case, as the app compares its own (std::env::args() == "--updated"): split
; by Windows' rules as Rust's std reads them (CommandLineToArgvW): the program
; name ends at a space or tab outside quotes; then spaces and tabs outside
; quotes separate arguments, a quote opens or closes a quoted part, two quotes
; inside one are a literal quote, and backslashes before a quote are halved,
; an odd one escaping the quote. ${GetOptions} would also take "--updatedX".
; OUT is 1 or 0 and must not be one of $R0-$R6, which this keeps.
!macro SeuOfficeHasArg ARG OUT
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  ; $R0 the command line, $R1 the position, $R2 the argument so far, $R3 the
  ; answer, $R4 the character, $R5 a count, $R6 1 inside quotes
  StrCpy $R0 $CMDLINE
  StrCpy $R1 0
  StrCpy $R2 ""
  StrCpy $R3 0
  StrCpy $R6 0
  ${Do}
    StrCpy $R4 $R0 1 $R1
    ${If} $R4 == ""
      ${Break}
    ${ElseIf} $R4 == '"'
      IntOp $R6 1 - $R6
    ${ElseIf} $R6 = 0
      ${If} $R4 == " "
      ${OrIf} $R4 == "$\t"
        ${Break}
      ${EndIf}
    ${EndIf}
    IntOp $R1 $R1 + 1
  ${Loop}
  StrCpy $R6 0
  ${Do}
    StrCpy $R4 $R0 1 $R1
    IntOp $R1 $R1 + 1
    StrCpy $R5 0
    ${If} $R6 = 0
      ${If} $R4 == " "
      ${OrIf} $R4 == "$\t"
        StrCpy $R5 1
      ${EndIf}
    ${EndIf}
    ${If} $R4 == ""
      ${Break}
    ${ElseIf} $R5 = 1
      ${If} $R2 S== "${ARG}"
        StrCpy $R3 1
      ${EndIf}
      StrCpy $R2 ""
    ${ElseIf} $R4 == "\"
      ${Do}
        IntOp $R5 $R5 + 1
        StrCpy $R4 $R0 1 $R1
        ${If} $R4 != "\"
          ${Break}
        ${EndIf}
        IntOp $R1 $R1 + 1
      ${Loop}
      ${If} $R4 == '"'
        IntOp $R4 $R5 % 2
        IntOp $R5 $R5 / 2
      ${Else}
        StrCpy $R4 0
      ${EndIf}
      ${Do}
        ${If} $R5 = 0
          ${Break}
        ${EndIf}
        StrCpy $R2 "$R2\"
        IntOp $R5 $R5 - 1
      ${Loop}
      ${If} $R4 = 1
        StrCpy $R2 '$R2"'
        IntOp $R1 $R1 + 1
      ${EndIf}
    ${ElseIf} $R4 == '"'
      ${If} $R6 = 1
        StrCpy $R4 $R0 1 $R1
        ${If} $R4 == '"'
          StrCpy $R2 '$R2"'
          IntOp $R1 $R1 + 1
        ${Else}
          StrCpy $R6 0
        ${EndIf}
      ${Else}
        StrCpy $R6 1
      ${EndIf}
    ${Else}
      StrCpy $R2 "$R2$R4"
    ${EndIf}
  ${Loop}
  ${If} $R2 S== "${ARG}"
    StrCpy $R3 1
  ${EndIf}
  StrCpy ${OUT} $R3
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
!macroend

; electron-updater starts this installer with --updated and, for an update in
; a window, without /P or /S ("--updated --force-run"); the CEF build's own
; updater adds /UPDATE (crates/shell/src/host/update/feed.rs). Tauri's template
; skips its pages only for /P, which its .onInit reads, so such an update
; stopped on the welcome page waiting for a click and the app never came back.
; The Electron build's installer showed only the progress page for an update
; and then reopened the app (customInstallMode, customFinishPage in
; apps/shell/build/installer.nsh); Tauri's passive mode is that.
;
; A hook cannot add to .onInit, and a function in this file cannot set
; $PassiveMode: the template declares it after including this file. MUI writes
; .onGUIInit, which runs after .onInit and before the first page, from the macro
; below when the first language file is included, after those declarations. It
; is MUI2's own (Contrib\Modern UI 2\Interface.nsh of NSIS 3.13, zlib/libpng
; license, see NOTICE) plus the update check. A silent install (/S) shows no
; pages and has no .onGUIInit. Started without --updated the wizard is
; unchanged.
;
; Passive mode has two more effects in the template, both undone for an
; update here:
; - Its reinstall page, passive, uninstalls an installed Tauri build of the
;   same version (a retry after an interrupted update) with that version's
;   uninstaller unless $UpdateMode is 1, before NSIS_HOOK_PREINSTALL has set
;   the folder aside. $UpdateMode is 1 for the pages, as /UPDATE has it.
; - Its CheckIfAppIsRunning closes a running app without asking
;   (RmForceShutdown) when passive. NSIS_HOOK_PREINSTALL asks the person to
;   close it instead (SeuOfficeAskToCloseApp).
;
; $UpdateMode before the WebView2 section would skip it, and it installs the
; runtime when it is missing: the first update from the Electron build must
; still get it, as before. The hidden section below, which the template's
; sections follow, puts $UpdateMode back for it; NSIS_HOOK_PREINSTALL sets it
; again for --updated. The CEF build's own updates pass /UPDATE, which .onInit
; reads, and skip the WebView2 section as before.
!macroundef MUI_FUNCTION_GUIINIT
!macro MUI_FUNCTION_GUIINIT
  Function .onGUIInit
    !insertmacro MUI_GUIINIT_OUTERDIALOG ""
    !ifdef MUI_PAGE_FUNCTION_GUIINIT
      Call "${MUI_PAGE_FUNCTION_GUIINIT}"
    !endif
    !ifdef MUI_CUSTOMFUNCTION_GUIINIT
      Call "${MUI_CUSTOMFUNCTION_GUIINIT}"
    !endif
    !insertmacro SeuOfficeHasArg "--updated" $0
    ${If} $0 = 1
      StrCpy $SeuOfficeUpdated 1
      StrCpy $PassiveMode 1
      ${If} $UpdateMode <> 1
        StrCpy $UpdateMode 1
        StrCpy $SeuOfficePagesUpdateMode 1
      ${EndIf}
    ${EndIf}
  FunctionEnd

  Section "-SeuOfficePagesDone"
    ${If} $SeuOfficePagesUpdateMode = 1
      StrCpy $UpdateMode 0
    ${EndIf}
  SectionEnd
!macroend

; Whether a process runs EXE, found the way the template's
; CheckIfAppIsRunning finds it (Restart Manager): $R1 is 1 or 0. Changes
; $0-$3 and $R0.
!macro SeuOfficeAppRunning EXE
  StrCpy $R1 0
  !insertmacro RestartManager_StartSession $R0
  ${If} $R0 != ""
    !insertmacro RestartManager_RegisterFile $R0 "${EXE}"
    ${If} $0 = 0
      System::Call 'RSTRTMGR::RmGetList(p R0, *i .r1, *i .r2, p 0, *i .r3) i .r0'
      ${If} $0 = ${ERROR_MORE_DATA}
        StrCpy $R1 1
      ${EndIf}
    ${EndIf}
    !insertmacro RestartManager_EndSession $R0
  ${EndIf}
!macroend

; An update started from the app (--updated) finds the app open: reopened
; while the update downloaded, or a window left open. The person closes it,
; with the app's own chance to save, and the update goes on; nothing is
; closed for them. Cancel ends the update before anything is written: the
; open app stays as it is and its updater offers the update again.
; The updater starts this installer and only then quits (electron-updater, and
; the CEF build's own at its end), so the app is usually still closing when
; the installer gets here: it is given a while to end by itself, as
; electron-builder's installer waited for it, and only an app still open
; after that is asked about.
!macro SeuOfficeAskToCloseApp
  StrCpy $R8 0
  ${Do}
    !insertmacro SeuOfficeAppRunning "$INSTDIR\${MAINBINARYNAME}.exe"
    ${If} $R1 <> 1
      ${Break}
    ${EndIf}
    IntOp $R8 $R8 + 1
    ${If} $R8 >= ${SEUOFFICE_CLOSE_WAIT}
      ${Break}
    ${EndIf}
    Sleep 500
  ${Loop}
  ${Do}
    !insertmacro SeuOfficeAppRunning "$INSTDIR\${MAINBINARYNAME}.exe"
    ${If} $R1 <> 1
      ${Break}
    ${EndIf}
    ${IfNot} ${Cmd} `MessageBox MB_ICONEXCLAMATION|MB_RETRYCANCEL "${PRODUCTNAME} is still open. Save your work and close ${PRODUCTNAME}, then click Retry to finish the update.$\r$\n$\r$\nCancel stops the update; the installed version stays as it is." IDRETRY`
      DetailPrint "${PRODUCTNAME} is still open; the update stopped. The installed version stays."
      SetErrorLevel 5
      Quit
    ${EndIf}
  ${Loop}
!macroend

; ---- the Electron install and the previous version ----

!macro SeuOfficeFindElectronInstall
  StrCpy $SeuOfficeOldKey ""
  StrCpy $R9 ""
  StrCpy $0 0
  seuoffice_scan:
    EnumRegKey $1 HKCU "${SEUOFFICE_UNINSTALL_ROOT}" $0
    StrCmp $1 "" seuoffice_scan_done
    IntOp $0 $0 + 1
    StrCmp $1 "${PRODUCTNAME}" seuoffice_scan
    ReadRegStr $2 HKCU "${SEUOFFICE_UNINSTALL_ROOT}\$1" "DisplayName"
    StrLen $4 "${PRODUCTNAME}"
    StrCpy $2 $2 $4
    StrCmp $2 "${PRODUCTNAME}" 0 seuoffice_scan
    ReadRegStr $3 HKCU "Software\$1" "InstallLocation"
    StrCmp $3 "" 0 seuoffice_have_dir
    ; or where the uninstaller the entry names lives: "<folder>\Uninstall SeuOffice.exe" /currentuser
    ReadRegStr $3 HKCU "${SEUOFFICE_UNINSTALL_ROOT}\$1" "UninstallString"
    StrCpy $4 $3 1
    StrCmp $4 '"' 0 +2
      StrCpy $3 $3 "" 1
    ${StrLoc} $5 $3 "\Uninstall ${PRODUCTNAME}.exe" ">"
    StrCmp $5 "" seuoffice_scan
    StrCpy $3 $3 $5
    seuoffice_have_dir:
    StrCpy $4 $3 1
    StrCmp $4 '"' 0 +3
      StrCpy $3 $3 "" 1
      StrCpy $3 $3 -1
    StrCpy $SeuOfficeOldKey $1
    StrCpy $R9 $3
  seuoffice_scan_done:
!macroend

; Nothing new was written: the installed version stays, and is started again
; when an update had closed it, so the person is back where they were. Its
; updater then finds the version unchanged, reports the failed install and
; offers the update again. An update asks nothing here: it may have been left
; to run with no one at the screen, and a message box would keep the app
; closed until someone answered it. The reason stays on its progress page for
; a moment instead. An installer a person started shows it in a message box.
!macro SeuOfficeKeepInstalled REASON
  DetailPrint "${REASON} The installed version stays."
  ${If} $UpdateMode = 1
    ${IfNot} ${Silent}
      Sleep ${SEUOFFICE_KEEP_NOTICE_MS}
    ${EndIf}
    nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "--updated"
  ${Else}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "${REASON}$\r$\n$\r$\nThe installed version of ${PRODUCTNAME} stays as it is. Close the program that uses it and try again."
    ${EndIf}
  ${EndIf}
  ; Quit, not Abort: Abort in the install section leaves the window open on
  ; its "aborted" page, which an update started from the app would leave
  ; waiting for a click after the message above
  SetErrorLevel 5
  Quit
!macroend

; Clears an attempt's restore state: .reg.pending first, and only once it is
; really gone the Uninstall key backup, the RunOnce entry and its script.
; Delete leaves a file a scan holds, so the file is looked for afterwards. A
; .reg.pending left without the rest (or without the committed attempt's
; marker, which callers remove after this) sends the next install to a
; rollback branch that imports the old Uninstall key over the healthy one or
; deletes it, so then everything stays for RunOnce or the next install to
; finish. $R7 is 1 when .reg.pending is still there, else 0.
!macro SeuOfficeClearRestoreState
  Delete "${SEUOFFICE_UNINSTALL_PENDING}"
  ${If} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING}"
    StrCpy $R7 "1"
  ${Else}
    StrCpy $R7 "0"
    Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
    DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
    Delete "${SEUOFFICE_RESTORE_SCRIPT}"
  ${EndIf}
!macroend

; Whether HKCU\${SEUOFFICE_UNINSTALL_KEY} is still there after DeleteRegKey,
; whose error flag is no answer: it is also set for a key that was already
; gone. EnumRegKey fails only when the key cannot be opened. OUT is 1 or 0.
!macro SeuOfficeUninstallKeyLeft OUT
  ClearErrors
  EnumRegKey ${OUT} HKCU "${SEUOFFICE_UNINSTALL_KEY}" 0
  ${If} ${Errors}
    StrCpy ${OUT} "0"
  ${Else}
    StrCpy ${OUT} "1"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; electron-updater's flag; Tauri's own is /UPDATE
  !insertmacro SeuOfficeHasArg "--updated" $0
  ${If} $0 = 1
    StrCpy $UpdateMode 1
  ${EndIf}

  !insertmacro SeuOfficeFindElectronInstall
  ${If} $R9 != ""
    DetailPrint "Taking over the Electron install in $R9"
    StrCpy $INSTDIR $R9
  ${EndIf}
  ; An update in a window asks; the template's check, after this hook, then
  ; finds nothing: the folder it looks in has been set aside below, or held
  ; no app.
  ${If} $SeuOfficeUpdated = 1
    !insertmacro SeuOfficeAskToCloseApp
  ${Else}
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${EndIf}

  ; The version in the folder stays beside it until the new one has started.
  ; Fail closed: when it cannot be set aside whole, nothing new is written and
  ; the installed version stays as it is (a locked file, an antivirus scan).
  StrCpy $SeuOfficePrevious ""
  StrCpy $SeuOfficeHadUninstall "0"
  System::Call 'kernel32::GetCurrentProcessId()i.r0'
  System::Call 'kernel32::GetTickCount()i.r1'
  StrCpy $SeuOfficeAttempt "${VERSION}-$0-$1"
  ; Never overwrite an unrecovered previous-version folder from an earlier interrupted install.
  ${If} ${FileExists} "$INSTDIR.previous\${MAINBINARYNAME}.exe"
  ${AndIfNot} ${FileExists} "$INSTDIR\${SEUOFFICE_COMPLETE_MARK}"
    !insertmacro SeuOfficeKeepInstalled "An unrecovered previous version backup exists in $INSTDIR.previous."
  ${EndIf}
  ; Idempotently reconcile leftover registry-recovery markers from an earlier interrupted attempt:
  ; 1. If the recorded attempt already wrote its attempt-completion marker (crash after commit),
  ;    finish clearing recovery artifacts and continue.
  ; 2. If uncommitted and .reg exists (folder already in place), retry reg import:
  ;    on exit 0 clean up and proceed; on failure preserve .reg/.reg.pending/RunOnce and abort.
  ; 3. If uncommitted Electron->Tauri delete-only marker, remove any failed Tauri key and clean up.
  ; 4. If .reg.pending is absent, any leftover .reg is an orphan from before RunOnce/Rename or
  ;    after commit/restore cleanup and is safe to delete.
  ; A step that does not go through (a key or .reg.pending that stays) stops the install with
  ; .reg.pending, the attempt marker, the backup and RunOnce in place for the next try.
  ${If} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING}"
    StrCpy $R0 ""
    StrCpy $R1 ""
    ClearErrors
    FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING}" r
    ${IfNot} ${Errors}
      FileRead $6 $R0
      FileRead $6 $R1
      FileClose $6
      ${TrimNewLines} $R0 $R0
      ${TrimNewLines} $R1 $R1
    ${EndIf}
    ; Nothing is reconciled before both lines are read: a .reg.pending that a scan holds
    ; or that is cut short says nothing about whether its attempt committed, and the
    ; branches below import the old Uninstall key over the installed one or delete it.
    ${If} $R1 != "backup"
    ${AndIf} $R1 != "delete-only"
      StrCpy $R0 ""
    ${EndIf}
    ${If} $R0 == ""
      !insertmacro SeuOfficeKeepInstalled "The uninstall restore state ${SEUOFFICE_UNINSTALL_PENDING} could not be read."
    ${EndIf}
    ${If} ${FileExists} "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$R0"
      !insertmacro SeuOfficeClearRestoreState
      ${If} $R7 == "1"
        !insertmacro SeuOfficeKeepInstalled "The finished install's restore state ${SEUOFFICE_UNINSTALL_PENDING} could not be removed."
      ${EndIf}
      Delete "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$R0"
    ${ElseIf} ${FileExists} "${SEUOFFICE_UNINSTALL_BACKUP}"
      nsExec::Exec '"$SYSDIR\reg.exe" import "${SEUOFFICE_UNINSTALL_BACKUP}"'
      Pop $1
      ${If} $1 != 0
        !insertmacro SeuOfficeKeepInstalled "An unrecovered previous uninstall backup exists in ${SEUOFFICE_UNINSTALL_BACKUP}."
      ${EndIf}
      !insertmacro SeuOfficeClearRestoreState
      ${If} $R7 == "1"
        !insertmacro SeuOfficeKeepInstalled "The restored install's restore state ${SEUOFFICE_UNINSTALL_PENDING} could not be removed."
      ${EndIf}
    ${ElseIf} $R1 == "delete-only"
      DeleteRegKey HKCU "${SEUOFFICE_UNINSTALL_KEY}"
      !insertmacro SeuOfficeUninstallKeyLeft $1
      ${If} $1 == "1"
        !insertmacro SeuOfficeKeepInstalled "The failed install's uninstall registration could not be removed."
      ${EndIf}
      !insertmacro SeuOfficeClearRestoreState
      ${If} $R7 == "1"
        !insertmacro SeuOfficeKeepInstalled "The restored install's restore state ${SEUOFFICE_UNINSTALL_PENDING} could not be removed."
      ${EndIf}
    ${Else}
      !insertmacro SeuOfficeKeepInstalled "An unrecovered uninstall restore state exists without ${SEUOFFICE_UNINSTALL_BACKUP}."
    ${EndIf}
  ${EndIf}
  Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
  ${IfNot} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING}"
    Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    ; the installer's own working folder is inside $INSTDIR (SetOutPath): leave it
    SetOutPath $TEMP
    ; a .previous left behind after a completed install must go first, or the rename below fails
    RMDir /r "$INSTDIR.previous"
    ${If} ${FileExists} "$INSTDIR.previous\*.*"
      !insertmacro SeuOfficeKeepInstalled "$INSTDIR.previous is in use and could not be removed."
    ${EndIf}
    ; Preserve any existing Tauri Uninstall key so Tauri->Tauri rollback restores it.
    ; Export .reg first, then register RunOnce, and only then write .reg.pending before Rename
    ; so a crash before RunOnce never leaves a pending lockout marker.
    ReadRegStr $0 HKCU "${SEUOFFICE_UNINSTALL_KEY}" "UninstallString"
    ${If} $0 == ""
      ReadRegStr $0 HKCU "${SEUOFFICE_UNINSTALL_KEY}" "DisplayVersion"
    ${EndIf}
    ${If} $0 != ""
      nsExec::Exec '"$SYSDIR\reg.exe" export "HKCU\${SEUOFFICE_UNINSTALL_KEY}" "${SEUOFFICE_UNINSTALL_BACKUP}" /y'
      Pop $1
      ${If} $1 != 0
      ${OrIfNot} ${FileExists} "${SEUOFFICE_UNINSTALL_BACKUP}"
        Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
        !insertmacro SeuOfficeKeepInstalled "Previous uninstall registration could not be backed up."
      ${EndIf}
      StrCpy $SeuOfficeHadUninstall "1"
    ${EndIf}
    ; a killed install puts the previous folder and uninstall key back at the next sign-in;
    ; written first, so no moment exists without it. Checks a per-attempt completion marker
    ; (not the previous version's static .seuoffice-install-complete) and checks .reg.pending
    ; BEFORE ever deleting HKCU\...\Uninstall\SeuOffice so recovery is fully idempotent.
    ; Exit code: 0 only from :done and :committed, the two lines reached after every step of
    ; the restore (or the committed attempt's cleanup) went through; any failed step jumps to
    ; :retry, which keeps .reg.pending, the attempt marker and the script for the RunOnce entry
    ; it writes again and exits 1. del exits 0 on a file it cannot remove and reg delete fails
    ; on a key that is already gone, so each delete is checked by looking for what it removed
    ; (if exist, reg query). The committed branch removes the attempt marker last: a
    ; .reg.pending left without it would send the next install to the rollback branches, which
    ; import the old Uninstall key over the healthy one or remove it. cmd reads a batch file one line at a time, so a script
    ; that deletes itself and then reads another line ends with "The batch file cannot be
    ; found." and exit code 1: (goto) ends the batch first, and the rest of that line, already
    ; read, deletes the file and sets the exit code.
    FileOpen $6 "${SEUOFFICE_RESTORE_SCRIPT}" w
    FileWrite $6 '@echo off$\r$\n'
    FileWrite $6 'if exist "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" goto committed$\r$\n'
    FileWrite $6 'if not exist "$INSTDIR.previous\${MAINBINARYNAME}.exe" goto reg_restore$\r$\n'
    FileWrite $6 'rmdir /s /q "$INSTDIR"$\r$\n'
    FileWrite $6 'if exist "$INSTDIR" goto retry$\r$\n'
    FileWrite $6 'move "$INSTDIR.previous" "$INSTDIR"$\r$\n'
    FileWrite $6 'if errorlevel 1 goto retry$\r$\n'
    FileWrite $6 'if not exist "$INSTDIR\${MAINBINARYNAME}.exe" goto retry$\r$\n'
    FileWrite $6 ':reg_restore$\r$\n'
    FileWrite $6 'if not exist "${SEUOFFICE_UNINSTALL_PENDING}" goto done$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_BACKUP}" goto reg_import$\r$\n'
    FileWrite $6 '"$SYSDIR\findstr.exe" /x /c:"delete-only" "${SEUOFFICE_UNINSTALL_PENDING}" >nul 2>&1$\r$\n'
    FileWrite $6 'if errorlevel 1 goto retry$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" delete "HKCU\${SEUOFFICE_UNINSTALL_KEY}" /f >nul 2>&1$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" query "HKCU\${SEUOFFICE_UNINSTALL_KEY}" >nul 2>&1$\r$\n'
    FileWrite $6 'if not errorlevel 1 goto retry$\r$\n'
    FileWrite $6 'goto reg_clear_pending$\r$\n'
    FileWrite $6 ':reg_import$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" delete "HKCU\${SEUOFFICE_UNINSTALL_KEY}" /f >nul 2>&1$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" query "HKCU\${SEUOFFICE_UNINSTALL_KEY}" >nul 2>&1$\r$\n'
    FileWrite $6 'if not errorlevel 1 goto retry$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" import "${SEUOFFICE_UNINSTALL_BACKUP}" >nul 2>&1$\r$\n'
    FileWrite $6 'if errorlevel 1 goto retry$\r$\n'
    FileWrite $6 ':reg_clear_pending$\r$\n'
    FileWrite $6 'del /f /q "${SEUOFFICE_UNINSTALL_PENDING}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING}" goto retry$\r$\n'
    FileWrite $6 ':done$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING}" goto retry$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING_TMP}" del /f /q "${SEUOFFICE_UNINSTALL_PENDING_TMP}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING_TMP}" goto retry$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_BACKUP}" del /f /q "${SEUOFFICE_UNINSTALL_BACKUP}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_BACKUP}" goto retry$\r$\n'
    FileWrite $6 '(goto) 2>nul & del "%~f0" & exit /b 0$\r$\n'
    FileWrite $6 ':committed$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING}" del /f /q "${SEUOFFICE_UNINSTALL_PENDING}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING}" goto retry$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING_TMP}" del /f /q "${SEUOFFICE_UNINSTALL_PENDING_TMP}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_PENDING_TMP}" goto retry$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_BACKUP}" del /f /q "${SEUOFFICE_UNINSTALL_BACKUP}" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "${SEUOFFICE_UNINSTALL_BACKUP}" goto retry$\r$\n'
    FileWrite $6 'if exist "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" del /f /q "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" >nul 2>&1$\r$\n'
    FileWrite $6 'if exist "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" goto retry$\r$\n'
    FileWrite $6 '(goto) 2>nul & del "%~f0" & exit /b 0$\r$\n'
    FileWrite $6 ':retry$\r$\n'
    FileWrite $6 '"$SYSDIR\reg.exe" add "HKCU\${SEUOFFICE_RUNONCE}" /v "${SEUOFFICE_RESTORE_VALUE}" /t REG_SZ /d "\"$SYSDIR\cmd.exe\" /c \"${SEUOFFICE_RESTORE_SCRIPT}\"" /f >nul 2>&1$\r$\n'
    FileWrite $6 'exit /b 1$\r$\n'
    FileClose $6
    WriteRegStr HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}" \
      '"$SYSDIR\cmd.exe" /c "${SEUOFFICE_RESTORE_SCRIPT}"'
    ; Stage both lines of .reg.pending to a temp file, verify write + 2-line read-back,
    ; and only then atomically Rename into place. Abort immediately on stale-file Delete,
    ; FileOpen, FileWrite, or read-back failure so a stale/partial .tmp is NEVER renamed.
    ${If} $SeuOfficeHadUninstall == "1"
      StrCpy $R2 "backup"
    ${Else}
      StrCpy $R2 "delete-only"
    ${EndIf}
    Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
    ${If} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
      Delete "${SEUOFFICE_RESTORE_SCRIPT}"
      Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
      !insertmacro SeuOfficeKeepInstalled "Stale uninstall restore staging file could not be removed."
    ${EndIf}
    ClearErrors
    StrCpy $6 ""
    FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING_TMP}" w
    ${If} ${Errors}
    ${OrIf} $6 == ""
      Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
      Delete "${SEUOFFICE_RESTORE_SCRIPT}"
      Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
      !insertmacro SeuOfficeKeepInstalled "Previous uninstall restore state could not be opened for staging."
    ${EndIf}
    ClearErrors
    FileWrite $6 "$SeuOfficeAttempt$\r$\n"
    FileWrite $6 "$R2$\r$\n"
    FileClose $6
    ${If} ${Errors}
      Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
      Delete "${SEUOFFICE_RESTORE_SCRIPT}"
      Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
      !insertmacro SeuOfficeKeepInstalled "Previous uninstall restore state could not be written."
    ${EndIf}
    ; Re-read both staged lines and confirm exact match before atomic Rename.
    StrCpy $R0 ""
    StrCpy $R1 ""
    StrCpy $6 ""
    ClearErrors
    FileOpen $6 "${SEUOFFICE_UNINSTALL_PENDING_TMP}" r
    ${If} ${Errors}
    ${OrIf} $6 == ""
      Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
      Delete "${SEUOFFICE_RESTORE_SCRIPT}"
      Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
      !insertmacro SeuOfficeKeepInstalled "Previous uninstall restore state could not be verified."
    ${EndIf}
    FileRead $6 $R0
    FileRead $6 $R1
    FileClose $6
    ${TrimNewLines} $R0 $R0
    ${TrimNewLines} $R1 $R1
    ${If} $R0 != "$SeuOfficeAttempt"
    ${OrIf} $R1 != "$R2"
      Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      DeleteRegValue HKCU "${SEUOFFICE_RUNONCE}" "${SEUOFFICE_RESTORE_VALUE}"
      Delete "${SEUOFFICE_RESTORE_SCRIPT}"
      Delete "${SEUOFFICE_UNINSTALL_BACKUP}"
      !insertmacro SeuOfficeKeepInstalled "Previous uninstall restore state failed 2-line read-back verification."
    ${EndIf}
    ClearErrors
    Rename "${SEUOFFICE_UNINSTALL_PENDING_TMP}" "${SEUOFFICE_UNINSTALL_PENDING}"
    ${If} ${Errors}
    ${OrIfNot} ${FileExists} "${SEUOFFICE_UNINSTALL_PENDING}"
      Delete "${SEUOFFICE_UNINSTALL_PENDING_TMP}"
      ; a .reg.pending that stays keeps RunOnce: nothing moved, its restore is a no-op
      !insertmacro SeuOfficeClearRestoreState
      !insertmacro SeuOfficeKeepInstalled "Previous uninstall restore state could not be committed."
    ${EndIf}
    ; a file another program holds keeps the folder in place: a few tries, then
    ; the install stops before writing anything rather than waiting on it
    StrCpy $R8 0
    ${Do}
      ClearErrors
      Rename "$INSTDIR" "$INSTDIR.previous"
      ${IfNot} ${Errors}
      ${AndIf} ${FileExists} "$INSTDIR.previous\${MAINBINARYNAME}.exe"
        StrCpy $SeuOfficePrevious "$INSTDIR.previous"
        ${Break}
      ${EndIf}
      IntOp $R8 $R8 + 1
      ${If} $R8 >= ${SEUOFFICE_SET_ASIDE_TRIES}
        ${Break}
      ${EndIf}
      Sleep 1000
    ${Loop}
    ${If} $SeuOfficePrevious == ""
      ; a .reg.pending that stays keeps RunOnce: the folder did not move, its restore is a no-op
      !insertmacro SeuOfficeClearRestoreState
      !insertmacro SeuOfficeKeepInstalled "A file of the installed version is in use."
    ${EndIf}
  ${EndIf}
  CreateDirectory "$INSTDIR"
  SetOutPath $INSTDIR
!macroend

; ---- what the Electron build's installer.nsh registered ----

!macro SeuOfficeIcon PROGID ICON
  WriteRegStr SHELL_CONTEXT "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\resources\${ICON}.ico"
!macroend

!macro SeuOfficeShellNew EXT PROGID
  ; under our ProgId only: a shared .ext\ShellNew would replace Office's template
  WriteRegStr SHELL_CONTEXT "Software\Classes\.${EXT}\${PROGID}\ShellNew" "FileName" "$INSTDIR\resources\shell-new\blank.${EXT}"
!macroend

!macro SeuOfficeUnShellNew EXT PROGID
  ReadRegStr $0 SHELL_CONTEXT "Software\Classes\.${EXT}\${PROGID}\ShellNew" "FileName"
  ${If} $0 == "$INSTDIR\resources\shell-new\blank.${EXT}"
    DeleteRegKey SHELL_CONTEXT "Software\Classes\.${EXT}\${PROGID}\ShellNew"
    DeleteRegKey /ifempty SHELL_CONTEXT "Software\Classes\.${EXT}\${PROGID}"
  ${EndIf}
!macroend

; Explorer's "Open with" only: never the extension's default program
!macro SeuOfficeOpenWith EXT PROGID DESCRIPTION ICON
  WriteRegStr SHELL_CONTEXT "Software\Classes\${PROGID}" "" "${DESCRIPTION}"
  WriteRegStr SHELL_CONTEXT "Software\Classes\${PROGID}\DefaultIcon" "" "$INSTDIR\resources\${ICON}.ico"
  WriteRegStr SHELL_CONTEXT "Software\Classes\${PROGID}\shell\open\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%1"'
  WriteRegNone SHELL_CONTEXT "Software\Classes\.${EXT}\OpenWithProgids" "${PROGID}"
!macroend

!macro SeuOfficeUnOpenWith EXT PROGID
  DeleteRegValue SHELL_CONTEXT "Software\Classes\.${EXT}\OpenWithProgids" "${PROGID}"
  DeleteRegKey SHELL_CONTEXT "Software\Classes\${PROGID}"
!macroend

!macro SeuOfficeCapability EXT PROGID
  WriteRegStr SHELL_CONTEXT "${SEUOFFICE_CAPABILITIES_KEY}\FileAssociations" ".${EXT}" "${PROGID}"
!macroend

!macro SeuOfficeRegister
  !insertmacro SeuOfficeIcon "seuoffice.WordDocument" "docx"
  !insertmacro SeuOfficeIcon "seuoffice.ExcelWorkbook" "xlsx"
  !insertmacro SeuOfficeIcon "seuoffice.ExcelMacroEnabledWorkbook" "xlsx"
  !insertmacro SeuOfficeIcon "seuoffice.Excel972003Workbook" "xlsx"
  !insertmacro SeuOfficeIcon "seuoffice.CSVDocument" "xlsx"
  !insertmacro SeuOfficeIcon "seuoffice.TSVDocument" "xlsx"
  !insertmacro SeuOfficeIcon "seuoffice.PowerPointPresentation" "pptx"
  !insertmacro SeuOfficeIcon "seuoffice.PDFDocument" "pdf"
  !insertmacro SeuOfficeIcon "seuoffice.MarkdownDocument" "md"
  !insertmacro SeuOfficeIcon "seuoffice.HTMLDocument" "html"
  !insertmacro SeuOfficeIcon "seuoffice.Diagram" "diagram"

  !insertmacro SeuOfficeShellNew "docx" "seuoffice.WordDocument"
  !insertmacro SeuOfficeShellNew "xlsx" "seuoffice.ExcelWorkbook"
  !insertmacro SeuOfficeShellNew "pptx" "seuoffice.PowerPointPresentation"

  !insertmacro SeuOfficeOpenWith "odt" "seuoffice.OpenDocumentText" "OpenDocument Text" "docx"
  !insertmacro SeuOfficeOpenWith "ods" "seuoffice.OpenDocumentSpreadsheet" "OpenDocument Spreadsheet" "xlsx"
  !insertmacro SeuOfficeOpenWith "hwp" "seuoffice.HWPDocument" "HWP Document" "hwp"
  !insertmacro SeuOfficeOpenWith "hwpx" "seuoffice.HWPXDocument" "HWPX Document" "hwp"
  !insertmacro SeuOfficeOpenWith "xmind" "seuoffice.MindMap" "Mind Map" "mindmap"
  !insertmacro SeuOfficeOpenWith "epub" "seuoffice.EPUBBook" "EPUB Book" "epub"
  !insertmacro SeuOfficeOpenWith "vsdx" "seuoffice.VSDXDrawing" "VSDX Drawing" "diagram"

  WriteRegStr SHELL_CONTEXT "Software\RegisteredApplications" "${PRODUCTNAME}" "${SEUOFFICE_CAPABILITIES_KEY}"
  WriteRegStr SHELL_CONTEXT "${SEUOFFICE_CAPABILITIES_KEY}" "ApplicationName" "${PRODUCTNAME}"
  WriteRegStr SHELL_CONTEXT "${SEUOFFICE_CAPABILITIES_KEY}" "ApplicationIcon" "$INSTDIR\${MAINBINARYNAME}.exe,0"
  !insertmacro SeuOfficeCapability "docx" "seuoffice.WordDocument"
  !insertmacro SeuOfficeCapability "xlsx" "seuoffice.ExcelWorkbook"
  !insertmacro SeuOfficeCapability "xlsm" "seuoffice.ExcelMacroEnabledWorkbook"
  !insertmacro SeuOfficeCapability "xls" "seuoffice.Excel972003Workbook"
  !insertmacro SeuOfficeCapability "pptx" "seuoffice.PowerPointPresentation"
  !insertmacro SeuOfficeCapability "csv" "seuoffice.CSVDocument"
  !insertmacro SeuOfficeCapability "tsv" "seuoffice.TSVDocument"
  !insertmacro SeuOfficeCapability "pdf" "seuoffice.PDFDocument"
  !insertmacro SeuOfficeCapability "md" "seuoffice.MarkdownDocument"
  !insertmacro SeuOfficeCapability "markdown" "seuoffice.MarkdownDocument"
  !insertmacro SeuOfficeCapability "html" "seuoffice.HTMLDocument"
  !insertmacro SeuOfficeCapability "htm" "seuoffice.HTMLDocument"
  !insertmacro SeuOfficeCapability "hwp" "seuoffice.HWPDocument"
  !insertmacro SeuOfficeCapability "hwpx" "seuoffice.HWPXDocument"
  !insertmacro SeuOfficeCapability "xmind" "seuoffice.MindMap"
  !insertmacro SeuOfficeCapability "epub" "seuoffice.EPUBBook"
  !insertmacro SeuOfficeCapability "drawio" "seuoffice.Diagram"
  !insertmacro SeuOfficeCapability "dio" "seuoffice.Diagram"
  !insertmacro SeuOfficeCapability "vsdx" "seuoffice.VSDXDrawing"
  !insertmacro SeuOfficeCapability "odt" "seuoffice.OpenDocumentText"
!macroend

; ---- the command line on the user's PATH ----
; Read and written unexpanded (REG_EXPAND_SZ), so %USERPROFILE%\bin entries
; survive; WordReplace searches ";PATH;" for ";dir;". Explorer is told, so a
; terminal opened afterwards sees it.

!macro SeuOfficeAddToPath DIR
  ReadRegStr $1 HKCU "Environment" "Path"
  StrLen $2 $1
  ${If} $2 < ${SEUOFFICE_PATH_MAX}
    ${WordReplace} ";$1;" ";${DIR};" ";" "+1" $3
    ${If} $3 == ";$1;"
      ${If} $1 == ""
        StrCpy $1 "${DIR}"
      ${Else}
        StrCpy $1 "$1;${DIR}"
      ${EndIf}
      WriteRegExpandStr HKCU "Environment" "Path" $1
      SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
    ${EndIf}
  ${EndIf}
!macroend

!macro SeuOfficeRemoveFromPath DIR
  ReadRegStr $1 HKCU "Environment" "Path"
  ${If} $1 != ""
    ${WordReplace} ";$1;" ";${DIR};" ";" "+" $3
    ${If} $3 != ";$1;"
      StrCpy $3 $3 -1
      StrCpy $3 $3 "" 1
      WriteRegExpandStr HKCU "Environment" "Path" $3
      SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
    ${EndIf}
  ${EndIf}
!macroend

; ---- after the files ----

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro SeuOfficeRegister
  !insertmacro SeuOfficeAddToPath "$INSTDIR\resources\cli"
  ; Explorer reads the associations again once
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'

  ${If} $SeuOfficePrevious != ""
  ${AndIf} $UpdateMode = 1
    ; the new app must start before the previous version goes
    Delete "${SEUOFFICE_START_MARK}"
    nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "--updated"
    StrCpy $5 0
    seuoffice_wait:
      ClearErrors
      FileOpen $6 "${SEUOFFICE_START_MARK}" r
      ${IfNot} ${Errors}
        FileRead $6 $7
        FileClose $6
        ${TrimNewLines} $7 $7
        StrCmp $7 "${VERSION}" seuoffice_started
      ${EndIf}
      IntOp $5 $5 + 1
      IntCmp $5 ${SEUOFFICE_START_WAIT} seuoffice_failed
      Sleep 500
      Goto seuoffice_wait
    seuoffice_failed:
      DetailPrint "The new version did not start; putting the previous one back"
      nsExec::Exec '"$SYSDIR\taskkill.exe" /f /t /im "${MAINBINARYNAME}.exe"'
      SetOutPath $TEMP
      StrCpy $R8 "0"
      ClearErrors
      RMDir /r "$INSTDIR"
      Rename "$SeuOfficePrevious" "$INSTDIR"
      ${If} ${Errors}
      ${OrIfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
        DetailPrint "Rollback directory restore failed; preserving .previous backup and RunOnce recovery."
        StrCpy $R8 "1"
      ${EndIf}
      ; Remove the failed Tauri entry, then restore the previous Tauri Uninstall key if one existed
      ; (on Electron->Tauri rollback, the Electron entry was left in place)
      ${If} $R8 == "0"
        DeleteRegKey HKCU "${SEUOFFICE_UNINSTALL_KEY}"
        !insertmacro SeuOfficeUninstallKeyLeft $0
        ${If} $0 == "1"
          DetailPrint "Rollback could not remove the failed uninstall registration; preserving backup and RunOnce recovery."
          StrCpy $R8 "1"
        ${ElseIf} $SeuOfficeHadUninstall == "1"
          ${If} ${FileExists} "${SEUOFFICE_UNINSTALL_BACKUP}"
            nsExec::Exec '"$SYSDIR\reg.exe" import "${SEUOFFICE_UNINSTALL_BACKUP}"'
            Pop $0
            ${If} $0 != 0
              DetailPrint "Rollback uninstall registry import failed (exit $0); preserving backup and RunOnce recovery."
              StrCpy $R8 "1"
            ${EndIf}
          ${Else}
            DetailPrint "Rollback uninstall backup is missing; preserving RunOnce recovery."
            StrCpy $R8 "1"
          ${EndIf}
        ${EndIf}
      ${EndIf}
      ; Only delete the backup, pending marker, and RunOnce recovery path after both directory and registry restore succeeded.
      ${If} $R8 == "0"
        !insertmacro SeuOfficeClearRestoreState
        ${If} $R7 == "1"
          DetailPrint "${SEUOFFICE_UNINSTALL_PENDING} could not be removed; RunOnce finishes the cleanup at the next sign-in."
        ${EndIf}
        ; the previous version starts and its updater sees the failed install
        nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "--updated"
        SetErrorLevel 3
        Quit
      ${EndIf}
      SetErrorLevel 4
      Quit
    seuoffice_started:
  ${EndIf}

  ; the install stands: write static and per-attempt completion markers, then clear
  ; pending/backup files BEFORE removing RunOnce so crashes never orphan backups without RunOnce.
  ; A .reg.pending that stays keeps the attempt marker and RunOnce: RunOnce's committed branch
  ; or the next install's finishes the cleanup without touching the new Uninstall key.
  FileOpen $6 "$INSTDIR\${SEUOFFICE_COMPLETE_MARK}" w
  FileClose $6
  ; The attempt marker is looked for, not assumed: without it a .reg.pending that stays reads
  ; as an attempt that did not commit, and RunOnce restores the previous version. The
  ; previous folder then stays too, so that restore puts the folder back with the
  ; Uninstall key instead of the old key over the new version.
  ClearErrors
  FileOpen $6 "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt" w
  ${IfNot} ${Errors}
    FileClose $6
  ${EndIf}
  !insertmacro SeuOfficeClearRestoreState
  ${If} $R7 == "0"
    Delete "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt"
  ${ElseIf} ${FileExists} "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt"
    DetailPrint "${SEUOFFICE_UNINSTALL_PENDING} could not be removed; RunOnce finishes the cleanup at the next sign-in."
  ${Else}
    DetailPrint "${SEUOFFICE_UNINSTALL_PENDING} could not be removed and the attempt marker could not be written; RunOnce restores the previous version at the next sign-in."
  ${EndIf}
  ${If} $SeuOfficePrevious != ""
    ${If} $R7 == "0"
    ${OrIf} ${FileExists} "$INSTDIR\${SEUOFFICE_ATTEMPT_PREFIX}$SeuOfficeAttempt"
      RMDir /r "$SeuOfficePrevious"
    ${EndIf}
  ${EndIf}
  ${If} $SeuOfficeOldKey != ""
    DeleteRegKey HKCU "${SEUOFFICE_UNINSTALL_ROOT}\$SeuOfficeOldKey"
    DeleteRegKey HKCU "Software\$SeuOfficeOldKey"
  ${EndIf}

  ; what the next update copies blocks from, as electron-builder's installer
  ; kept itself: this installer, and its block map when the updater
  ; downloaded one beside it (otherwise the updater fetches this version's)
  CreateDirectory "${SEUOFFICE_UPDATER_CACHE}"
  Delete "${SEUOFFICE_UPDATER_CACHE}\current.blockmap"
  CopyFiles /SILENT "$EXEPATH" "${SEUOFFICE_UPDATER_CACHE}\installer.exe"
  ${If} ${FileExists} "$EXEDIR\current.blockmap"
    CopyFiles /SILENT "$EXEDIR\current.blockmap" "${SEUOFFICE_UPDATER_CACHE}\current.blockmap"
  ${EndIf}

  ; electron-updater's --force-run, outside an update that started the app above
  ${If} $SeuOfficePrevious == ""
  ${OrIf} $UpdateMode <> 1
    ClearErrors
    ${GetOptions} $CMDLINE "--force-run" $0
    ${IfNot} ${Errors}
      ${If} $UpdateMode = 1
        nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "--updated"
      ${Else}
        nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; an update keeps the folder: the PATH entry and the registrations stay
  ${If} $UpdateMode <> 1
    !insertmacro SeuOfficeRemoveFromPath "$INSTDIR\resources\cli"
    !insertmacro SeuOfficeUnShellNew "docx" "seuoffice.WordDocument"
    !insertmacro SeuOfficeUnShellNew "xlsx" "seuoffice.ExcelWorkbook"
    !insertmacro SeuOfficeUnShellNew "pptx" "seuoffice.PowerPointPresentation"
    !insertmacro SeuOfficeUnOpenWith "odt" "seuoffice.OpenDocumentText"
    !insertmacro SeuOfficeUnOpenWith "ods" "seuoffice.OpenDocumentSpreadsheet"
    !insertmacro SeuOfficeUnOpenWith "hwp" "seuoffice.HWPDocument"
    !insertmacro SeuOfficeUnOpenWith "hwpx" "seuoffice.HWPXDocument"
    !insertmacro SeuOfficeUnOpenWith "xmind" "seuoffice.MindMap"
    !insertmacro SeuOfficeUnOpenWith "epub" "seuoffice.EPUBBook"
    !insertmacro SeuOfficeUnOpenWith "vsdx" "seuoffice.VSDXDrawing"
    DeleteRegValue SHELL_CONTEXT "Software\RegisteredApplications" "${PRODUCTNAME}"
    DeleteRegKey SHELL_CONTEXT "${SEUOFFICE_CAPABILITIES_KEY}"
    DeleteRegKey /ifempty SHELL_CONTEXT "Software\seuoffice"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
!macroend
