# Recorduo for Windows x64

Run the build from PowerShell 7 on Windows. The scripts only package an existing AMD64 application and inspect the resulting file. Neither script launches Recorduo, runs setup, writes the registry or downloads dependencies.

## Tools

1. Extract the [NSIS 3.13 ZIP](https://sourceforge.net/projects/nsis/files/NSIS%203/3.13/nsis-3.13.zip/download) into a separate tools directory. The [Tauri mirror](https://github.com/tauri-apps/binary-releases/releases/tag/nsis-3.13) carries the same archive. Its SHA-256 is `ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8`. Verify the complete archive before extracting it. The build checks the extracted `Bin\makensis.exe` against the pinned compiler hash and disables global NSIS configuration.
2. For static inspection, use the full [7-Zip x64 CLI](https://github.com/ip7z/7zip/releases/tag/26.07) with its matching `7z.dll`. The `7za` standalone variant lacks the NSIS handler. The tested `7z2607-x64.exe` distribution has SHA-256 `8e060d5a418d7f546bfe731676c8eccf7955f529f17b15a33bf4059200c37e49`. 7-Zip is only a verification tool and is excluded from the installer.

Keep tools separate from the repository and payload. NSIS uses its Unicode x86 bootstrapper to install the AMD64 application on 64-bit Windows. The stock wizard, System and nsDialogs plug-ins and zlib compressor come from NSIS. [NSIS-COPYING.txt](NSIS-COPYING.txt) reproduces the upstream licensing information and is included in the installed `licenses` directory.

## Build and inspect

The following example assumes the current directory is `packaging\windows`. Replace the paths with the actual locations of the tools and release staging directory.

```powershell
$env:NSISDIR = (Resolve-Path '..\..\.local\tools\nsis-3.13').Path
$payload = '.\release\payload'
$exe = '.\release\Recorduo-0.1.0-Windows-x64.exe'
.\build-installer.ps1 -Payload $payload -Output $exe -Version 0.1.0
.\verify-installer.ps1 -Payload $payload -Installer $exe -ExtractTo '.\release\inspection' -SevenZip '..\..\.local\tools\7zip\7z.exe'
```

Supply an audited, frozen payload containing `Recorduo.exe` at the root, its runtime dependencies, assets and license notices. The public payload checker accepts the main application, the reviewed five speech DLLs, and the pinned notices and assets. It rejects the first-run cache and any other binary. Recorduo.ico supplies the installer icon. The script rejects private profile files, `UserData`, `portable.flag`, reparse points and paths containing the dollar sign. Keep the unsigned output outside the payload. Choose new paths for the installer and inspection directory on each run.

The application files are packaged in ordinal path order with file timestamps omitted. The verifier extracts into the requested directory, compares each payload file by SHA-256, checks the added NSIS license and wizard resources, checks for an executable uninstaller stub, and rejects extra files. It leaves the inspected files in place. A static check cannot validate the interactive installation, uninstallation or signing identity.

## Installation and removal

The installer runs offline at user privilege and uses the fixed location `%LOCALAPPDATA%\Programs\Recorduo`. It requires a new directory, ignores custom destination overrides and refuses to replace a previous installation or a portable copy. To upgrade, close Recorduo, uninstall the installed copy first and keep any personal files outside the installation directory. Existing Start menu shortcuts are left alone.

Windows Settings lists Recorduo under Installed apps for the current user. Uninstall checks the registered path, version and uninstaller hash. It refuses portable installations and directory links, and removes only unchanged files named in the embedded build manifest plus the registered uninstaller and unchanged shortcut. It removes only empty directories. User profiles, recordings, recovery files and additional files remain in place. If the directory is still present after removal, inspect and relocate any files you want to keep before reinstalling.

