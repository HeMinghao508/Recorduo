; Compiled by build-installer.ps1 using stock NSIS 3.13.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor zlib
SetDateSave off
CRCCheck force
!include "manifest.nsh"
!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\Recorduo.Desktop"
!define DEST "$LOCALAPPDATA\Programs\Recorduo"
!define LINK "$SMPROGRAMS\Recorduo.lnk"
Name "Recorduo ${VERSION}"
OutFile "Recorduo-Windows-x64.exe"
InstallDir "${DEST}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Recorduo"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Recorduo (x64) Setup"
VIAddVersionKey "FileVersion" "${VERSION}.0"
VIAddVersionKey "LegalCopyright" "Recorduo contributors"
!ifdef APP_ICON
  !define MUI_ICON "${APP_ICON}"
  !define MUI_UNICON "${APP_ICON}"
!endif
!define MUI_WELCOMEPAGE_TEXT "$(Welcome)"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString Welcome ${LANG_ENGLISH} "Install Recorduo for this user in:$\r$\n$\r$\n$INSTDIR$\r$\n$\r$\nOpen Recorduo from the Start menu. Uninstalling keeps your projects and settings."
LangString Welcome ${LANG_SIMPCHINESE} "仅为当前用户安装 Recorduo，安装位置为$\r$\n$\r$\n$INSTDIR$\r$\n$\r$\n安装后可从开始菜单打开。卸载时会保留你的工程和设置。"
LangString Conflict ${LANG_ENGLISH} "Cannot create a new installation here. Uninstall any existing installed copy first. Keep portable copies in a separate folder.$\r$\n$INSTDIR"
LangString Conflict ${LANG_SIMPCHINESE} "无法在此位置创建新安装。请先卸载已有安装版，并将便携版放在单独的文件夹。$\r$\n$INSTDIR"
LangString Unsafe ${LANG_ENGLISH} "The installation path or registration has changed. Setup has stopped to protect existing files."
LangString Unsafe ${LANG_SIMPCHINESE} "安装目录或注册信息已变更。为保护已有文件，操作已停止。"
LangString Failed ${LANG_ENGLISH} "Installation could not finish. Check available disk space and write permissions."
LangString Failed ${LANG_SIMPCHINESE} "安装未完成。请检查剩余磁盘空间和写入权限。"
LangString Busy ${LANG_ENGLISH} "Close Recorduo and retry the uninstall."
LangString Busy ${LANG_SIMPCHINESE} "请关闭 Recorduo 后重新卸载。"
LangString Architecture ${LANG_ENGLISH} "Recorduo requires 64-bit Windows."
LangString Architecture ${LANG_SIMPCHINESE} "Recorduo 需要 64 位 Windows。"

!macro StopWith message
  MessageBox MB_ICONSTOP|MB_OK "$(${message})" /SD IDOK
  SetErrorLevel 1
  Abort
!macroend

!macro RefuseLink path
  StrCpy $0 "${path}"
  System::Call 'kernel32::GetFileAttributesW(w r0)i.r1'
  ${If} $1 != -1
    IntOp $1 $1 & 0x400
    ${If} $1 != 0
      !insertmacro StopWith Unsafe
    ${EndIf}
  ${EndIf}
!macroend

; Hash existing bytes using the system SHA-256 provider. A locked, changed
; or unreadable file is never selected for deletion. Input $0, output $Digest.
Var Digest
!macro HashFunction prefix
Function ${prefix}FileDigest
  StrCpy $Digest ""
  System::Call 'kernel32::GetFileAttributesW(w r0)i.r1'
  IntOp $1 $1 & 0x410
  IntCmp $1 0 0 done done
  System::Call 'kernel32::CreateFileW(w r0,i 0x80000000,i 1,p 0,i 3,i 0x200000,p 0)p.r2'
  IntPtrCmp $2 -1 done
  System::Call 'kernel32::GetFileSizeEx(p r2,*l .r1)i.r6'
  StrCmp $6 0 close
  System::Int64Op $1 > 1992294400
  Pop $6
  StrCmp $6 1 close
  ${If} $1 == 0
    StrCpy $Digest "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855"
    Goto close
  ${EndIf}
  System::Call 'kernel32::CreateFileMappingW(p r2,p 0,i 2,i 0,i 0,p 0)p.r3'
  IntPtrCmp $3 0 close
  System::Call 'kernel32::MapViewOfFile(p r3,i 4,i 0,i 0,p 0)p.r4'
  IntPtrCmp $4 0 unmap
  System::Alloc 32
  Pop $5
  IntPtrCmp $5 0 release
  System::Call 'crypt32::CryptHashCertificate2(w "SHA256",i 0,p 0,p r4,i r1,p r5,*i 32)i.r6'
  ${If} $6 != 0
    System::Call 'crypt32::CryptBinaryToStringW(p r5,i 32,i 0x4000000c,w .r7,*i 65)i.r6'
    ${If} $6 != 0
      StrCpy $Digest $7
    ${EndIf}
  ${EndIf}
  System::Free $5
release:
  System::Call 'kernel32::UnmapViewOfFile(p r4)'
unmap:
  System::Call 'kernel32::CloseHandle(p r3)'
close:
  System::Call 'kernel32::CloseHandle(p r2)'
done:
FunctionEnd
!macroend

!insertmacro HashFunction ""
!insertmacro HashFunction "un."

Function .onInit
  SetShellVarContext current
  SetRegView 64
  StrCpy $INSTDIR "${DEST}"
  ${IfNot} ${RunningX64}
    !insertmacro StopWith Architecture
  ${EndIf}
FunctionEnd

Section "Recorduo"
  ; A caller-supplied /D must never redirect a write into another tree.
  StrCpy $INSTDIR "${DEST}"
  StrLen $1 $INSTDIR
  IntOp $1 $1 + ${MAX_RELATIVE}
  ${If} $1 >= 258
    !insertmacro StopWith Conflict
  ${EndIf}
  ClearErrors
  ReadRegStr $0 HKCU "${ARP}" "UninstallString"
  IfErrors +2
  Goto conflict
  !insertmacro RefuseLink "$LOCALAPPDATA\Programs"
  CreateDirectory "$LOCALAPPDATA\Programs"
  ; Exclusive directory creation rejects existing paths, including portable
  ; copies, empty directories, junctions and concurrent installation attempts.
  StrCpy $0 $INSTDIR
  System::Call 'kernel32::CreateDirectoryW(w r0,p 0)i.r1'
  StrCmp $1 0 conflict
  ClearErrors
  SetOverwrite off
  !insertmacro InstallPayload
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfErrors failed
  StrCpy $0 "$INSTDIR\Uninstall.exe"
  Call FileDigest
  StrCmp $Digest "" failed
  ClearErrors
  WriteRegStr HKCU "${ARP}" "InstallerDigest" "$Digest"
  WriteRegStr HKCU "${ARP}" "DisplayName" "Recorduo"
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '"$INSTDIR\Recorduo.exe",0'
  WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ARP}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${ESTIMATED_KB}
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  IfErrors failed
  IfFileExists "${LINK}" complete
  CreateShortcut "${LINK}" "$INSTDIR\Recorduo.exe"
  IfErrors complete
  StrCpy $0 "${LINK}"
  Call FileDigest
  WriteRegStr HKCU "${ARP}" "ShortcutDigest" "$Digest"
  Goto complete
conflict:
  !insertmacro StopWith Conflict
failed:
  !insertmacro StopWith Failed
complete:
SectionEnd

!macro RemoveOriginal relative sha
  StrCpy $0 "$INSTDIR\${relative}"
  Call un.FileDigest
  ${If} $Digest == "${sha}"
    ClearErrors
    Delete "$0"
    IfErrors inuse
  ${EndIf}
!macroend

Function un.onInit
  SetShellVarContext current
  SetRegView 64
FunctionEnd

Section "Uninstall"
  StrCmp $INSTDIR "${DEST}" 0 refuse
  ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
  StrCmp $0 $INSTDIR 0 refuse
  ReadRegStr $0 HKCU "${ARP}" "DisplayVersion"
  StrCmp $0 "${VERSION}" 0 refuse
  IfFileExists "$INSTDIR\portable.flag" refuse
  !insertmacro RefuseLink "$LOCALAPPDATA\Programs"
  !insertmacro RefuseLink "$INSTDIR"
  !insertmacro CheckSubdirectories
  StrCpy $0 "$INSTDIR\Uninstall.exe"
  Call un.FileDigest
  ReadRegStr $1 HKCU "${ARP}" "InstallerDigest"
  StrCmp $Digest "" refuse
  StrCmp $Digest $1 0 refuse
  SetOutPath "$TEMP"
  !insertmacro RemovePayload
  ReadRegStr $8 HKCU "${ARP}" "ShortcutDigest"
  ${If} $8 != ""
    StrCpy $0 "${LINK}"
    Call un.FileDigest
    ${If} $Digest == $8
      Delete "$0"
    ${EndIf}
  ${EndIf}
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "${ARP}"
  RMDir "$INSTDIR"
  Goto finished
refuse:
  !insertmacro StopWith Unsafe
inuse:
  !insertmacro StopWith Busy
finished:
SectionEnd
