# Static inspection only. Never launch the installer, uninstaller or packaged app.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Payload,
    [Parameter(Mandatory)][string]$Installer,
    [Parameter(Mandatory)][string]$ExtractTo,
    [string]$SevenZip
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$source = (Get-Item -LiteralPath $Payload).FullName.TrimEnd('\') + '\'
$package = (Get-Item -LiteralPath $Installer).FullName
$dest = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ExtractTo)
if ((Test-Path -LiteralPath $dest) -or $dest.StartsWith($source, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'ExtractTo must be a new directory outside the payload.'
}
if (!$SevenZip) {
    $SevenZip = Join-Path (Split-Path -Parent $PSScriptRoot) 'installer-tools\7zip\7z.exe'
    if (!(Test-Path -LiteralPath $SevenZip -PathType Leaf)) {
        $SevenZip = Join-Path $env:ProgramFiles '7-Zip\7z.exe'
    }
}
$SevenZip = (Get-Item -LiteralPath $SevenZip).FullName
if ([IO.Path]::GetFileName($SevenZip) -ine '7z.exe' -or $SevenZip -ieq $package) {
    throw 'Select a trusted 7-Zip CLI.'
}
$expected = @{}
foreach ($file in Get-ChildItem -LiteralPath $source -Recurse -File -Force) {
    $relative = $file.FullName.Substring($source.Length)
    if ($relative -match '(^|\\)(portable\.flag|UserData|desktop\.json|preferences\.json|settings\.json|Uninstall\.exe)(\\|$)') {
        throw "Private or reserved payload entry: $relative"
    }
    $expected[$relative] = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
}
if (!$expected.ContainsKey('Recorduo.exe')) { throw 'Missing Recorduo.exe' }
$files = $expected.Count
$expected['licenses\NSIS-3.13.txt'] = (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot 'NSIS-COPYING.txt')).Hash
# Exact NSIS 3.13 wizard image and stock Unicode plug-ins, extracted by 7-Zip.
$expected['$PLUGINSDIR\modern-wizard.bmp'] = '3AD2DC318056D0A2024AF1804EA741146CFC18CC404649A44610CBF8B2056CF2'
$expected['$PLUGINSDIR\nsDialogs.dll'] = '9C76F4D53CEEE2A471C936E0899688405E1009CE962D140E9ACB49ED68D114CB'
$expected['$PLUGINSDIR\System.dll'] = 'AFE032F942E2ED0BF7494EC08BA813F5739FB522C640BDE81D30ECAF9F894432'

$directory = New-Item -ItemType Directory -Path $dest
$prefix = $directory.FullName.TrimEnd('\') + '\'
& $SevenZip x -tNsis -y -aos "-o$dest" -- $package | Out-Host
if ($LASTEXITCODE -ne 0) { throw "7-Zip extraction failed ($LASTEXITCODE)." }
$uninstaller = $false
foreach ($file in Get-ChildItem -LiteralPath $dest -File -Recurse -Force) {
    $relative = $file.FullName.Substring($prefix.Length)
    if ($relative -ieq 'Uninstall.exe') {
        $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($file.FullName))
        try { $uninstaller = $reader.ReadUInt16() -eq 0x5A4D } finally { $reader.Dispose() }
        continue
    }
    if (!$expected.ContainsKey($relative)) { throw "Unexpected file: $relative" }
    if ((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $expected[$relative]) {
        throw "SHA256 mismatch: $relative"
    }
    $expected.Remove($relative)
}
if (!$uninstaller) { throw 'Missing or invalid NSIS uninstaller stub.' }
if ($expected.Count) { throw ('Missing files: ' + ($expected.Keys -join ', ')) }
[pscustomobject]@{
    Installer = $package
    SHA256 = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash
    PayloadFilesVerified = $files
    ExtractedTo = $dest
}
