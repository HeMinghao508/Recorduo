# Windows PowerShell 5.1 or PowerShell 7 on Windows. No network or elevation required.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Payload,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][ValidatePattern('^\d{1,5}\.\d{1,5}\.\d{1,5}$')][string]$Version
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Run this script on Windows.' }
foreach ($part in $Version.Split('.')) {
    if ([int]$part -gt 65535 -or [string][int]$part -cne $part) { throw 'Invalid version component.' }
}
$root = (Get-Item -LiteralPath $Payload -Force)
& "$PSScriptRoot\..\check-payload.ps1" -Directory $root.FullName
if (!$root.PSIsContainer -or $root.Parent -eq $null -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Supply a dedicated payload directory, not a drive or link.'
}
$prefix = $root.FullName.TrimEnd('\') + '\'
$outPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if ([IO.Path]::GetExtension($outPath) -ine '.exe' -or (Test-Path -LiteralPath $outPath) -or
    $outPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Output must be a new .exe outside the payload.'
}
$nsis = $env:NSISDIR
if (!$nsis) {
    $nsis = Join-Path (Split-Path -Parent $PSScriptRoot) 'installer-tools\nsis-3.13'
    if (!(Test-Path -LiteralPath $nsis -PathType Container)) {
        $nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS'
    }
}
$compiler = Join-Path $nsis 'Bin\makensis.exe'
$expected = '65343C225EC88393CC4453B0963CAF63F763F42F48CB55736D51893FF2E29D4A'
if (!(Test-Path -LiteralPath $compiler -PathType Leaf) -or
    (Get-FileHash -LiteralPath $compiler -Algorithm SHA256).Hash -ne $expected) {
    throw 'Set NSISDIR to the extracted NSIS 3.13 directory. See README.md for the verified archive.'
}

# Read the PE machine field without ever launching the application.
$exe = Join-Path $prefix 'Recorduo.exe'
$reader = [IO.BinaryReader]::new([IO.File]::OpenRead($exe))
try {
    if ($reader.ReadUInt16() -ne 0x5A4D) { throw 'Missing DOS header.' }
    $reader.BaseStream.Position = 60
    $reader.BaseStream.Position = $reader.ReadUInt32()
    if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
        throw 'Recorduo.exe must be an AMD64 PE file.'
    }
} finally { $reader.Dispose() }

# Expand explicitly. One list feeds both the installer and the uninstaller.
# Reject links before descent, private data, and names that could expand in NSIS.
$files = @{}
$folders = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
$queue = [Collections.Generic.Queue[string]]::new()
$queue.Enqueue($prefix)
while ($queue.Count) {
    foreach ($item in Get-ChildItem -LiteralPath ($queue.Dequeue()) -Force) {
        $name = $item.Name
        $relative = $item.FullName.Substring($prefix.Length)
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.FullName -match '[$"\x00-\x1f]' -or
            $name -in @('portable.flag','UserData','desktop.json','preferences.json','settings.json','.git','.env','Uninstall.exe') -or
            $name -match '^Recovery(-.*)?\.(recorduo|miostudio)$' -or $name -match '[ .]$') {
            throw "Unsafe or private payload entry: $relative"
        }
        if ($item.PSIsContainer) {
            $queue.Enqueue($item.FullName)
            [void]$folders.Add($relative)
        } else {
            if ($files.ContainsKey($relative)) { throw "Duplicate filename: $relative" }
            $files[$relative] = $item.FullName
        }
    }
}
$notice = 'licenses\NSIS-3.13.txt'
$noticeSource = Join-Path $PSScriptRoot 'NSIS-COPYING.txt'
if ($files.ContainsKey($notice) -and
    (Get-FileHash -LiteralPath $files[$notice]).Hash -ne (Get-FileHash -LiteralPath $noticeSource).Hash) {
    throw "Conflicting license file: $notice"
}
$files[$notice] = $noticeSource
[void]$folders.Add('licenses')
[string[]]$paths = $files.Keys
[string[]]$dirs = @($folders)
[Array]::Sort($paths, [StringComparer]::Ordinal)
[Array]::Sort($dirs, [StringComparer]::Ordinal)
$manifest = [Collections.Generic.List[string]]::new()
$remove = [Collections.Generic.List[string]]::new()
$manifest.Add('!define VERSION "' + $Version + '"')
if ($files.ContainsKey('Recorduo.ico')) {
    $manifest.Add('!define APP_ICON "' + $files['Recorduo.ico'] + '"')
}
$manifest.Add('!macro InstallPayload')
$total = 0L
$longest = 0
$previousFolder = $null
foreach ($path in $paths) {
    $source = $files[$path]
    if ($source -match '[$"\x00-\x1f]') { throw "Unsupported NSIS source path: $source" }
    $length = (Get-Item -LiteralPath $source).Length
    $total += $length
    if ($total -gt 1900MB) { throw 'Payload exceeds the size limit of this installer.' }
    $longest = [Math]::Max($longest, $path.Length)
    $folder = [IO.Path]::GetDirectoryName($path)
    $destination = '$INSTDIR'
    if ($folder) { $destination += '\' + $folder }
    if ($destination -cne $previousFolder) {
        $manifest.Add('  SetOutPath "' + $destination + '"')
        $previousFolder = $destination
    }
    $manifest.Add('  File "/oname=' + [IO.Path]::GetFileName($path) + '" "' + $source + '"')
    $digest = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash
    $line = '  !insertmacro RemoveOriginal "' + $path + '" "' + $digest + '"'
    if ($path -ieq 'Recorduo.exe') { $remove.Insert(0,$line) } else { $remove.Add($line) }
}
$manifest.Add('!macroend')
$manifest.Add('!define ESTIMATED_KB ' + [Math]::Ceiling($total / 1KB))
$manifest.Add('!define MAX_RELATIVE ' + $longest)
$manifest.Add('!macro CheckSubdirectories')
foreach ($dir in $dirs) { $manifest.Add('  !insertmacro RefuseLink "$INSTDIR\' + $dir + '"') }
$manifest.Add('!macroend')
$manifest.Add('!macro RemovePayload')
$manifest.AddRange($remove)
[Array]::Reverse($dirs)
foreach ($dir in $dirs) { $manifest.Add('  RMDir "$INSTDIR\' + $dir + '"') }
$manifest.Add('!macroend')

# Work next to the destination. Publish by a non-overwriting rename on the same volume.
$outDir = [IO.Path]::GetDirectoryName($outPath)
[void][IO.Directory]::CreateDirectory($outDir)
$temp = Join-Path $outDir ('.recorduo-build-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($temp)
$main = Join-Path $temp 'Recorduo.nsi'
$include = Join-Path $temp 'manifest.nsh'
$built = Join-Path $temp 'Recorduo-Windows-x64.exe'
try {
    [IO.File]::Copy((Join-Path $PSScriptRoot 'Recorduo.nsi'), $main)
    [IO.File]::WriteAllLines($include, $manifest, [Text.UTF8Encoding]::new($true))
    & $compiler /V2 /NOCONFIG /WX /INPUTCHARSET UTF8 $main
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $built -PathType Leaf)) {
        throw "NSIS compilation failed ($LASTEXITCODE)."
    }
    [IO.File]::Move($built, $outPath)
} finally {
    foreach ($generated in @($include, $main, $built)) { [IO.File]::Delete($generated) }
    [IO.Directory]::Delete($temp, $false)
}
Get-FileHash -LiteralPath $outPath -Algorithm SHA256
