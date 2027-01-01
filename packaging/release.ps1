#Requires -Version 7.2
# Produce local review artifacts only. No signing or upload.
[CmdletBinding(DefaultParameterSetName='Cached')]
param(
    [Parameter(Mandatory)][string]$Destination,
    [Parameter(Mandatory)][string]$SevenZip,
    [Parameter(ParameterSetName='Cached')][string]$Runtime,
    [Parameter(ParameterSetName='Network',Mandatory)][switch]$FetchRuntime,
    [switch]$FetchCrates
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Get-Content -LiteralPath "$root\native\desktop\Cargo.toml" -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Missing version' }
$version = $Matches[1]
if (Test-Path -LiteralPath $Destination) { throw 'Release destination must be new.' }
$seven = (Get-Item -LiteralPath $SevenZip).FullName
$target = [IO.Directory]::CreateDirectory($Destination).FullName
$work = [IO.Directory]::CreateDirectory("$root\.local\packages\$([guid]::NewGuid())").FullName
$prefix = "$target\Recorduo-$version-windows-x64-FirstRun"
$setup = "$prefix-Setup.exe"
$zip = "$prefix-Portable.zip"
& "$PSScriptRoot\build.ps1" -Fetch:$FetchCrates
$stageArgs = if ($FetchRuntime) { @{FetchRuntime=$true} } else { @{Runtime=$Runtime} }
$cache = "$work\verification"
$payload = & "$PSScriptRoot\stage.ps1" -Destination "$work\Recorduo" -VerificationCache $cache @stageArgs
if ([Diagnostics.FileVersionInfo]::GetVersionInfo("$payload\Recorduo.exe").ProductVersion -ne $version) {
    throw 'Version mismatch.'
}
& "$PSScriptRoot\windows\build-installer.ps1" -Payload $payload -Output $setup -Version $version
& "$PSScriptRoot\windows\verify-installer.ps1" -Payload $payload -Installer $setup -ExtractTo "$work\installed" -SevenZip $seven
& "$PSScriptRoot\check-startup.ps1" -Directory "$work\installed" -Components $cache

[IO.File]::WriteAllBytes("$payload\portable.flag",[byte[]]@())
[IO.Compression.ZipFile]::CreateFromDirectory($payload,$zip,[IO.Compression.CompressionLevel]::Fastest,$true)
[IO.Compression.ZipFile]::ExtractToDirectory($zip,"$work\portable")
$portable = "$work\portable\Recorduo"
function Get-Inventory([string]$dir) {
    Get-ChildItem -LiteralPath $dir -File -Recurse -Force | ForEach-Object {
        (Get-FileHash -LiteralPath $_.FullName).Hash + '  ' + [IO.Path]::GetRelativePath($dir,$_.FullName)
    }
}
if (Compare-Object (Get-Inventory $payload) (Get-Inventory $portable)) { throw 'Portable archive differs from payload.' }
& "$PSScriptRoot\check-startup.ps1" -Directory $portable -Components $cache
Get-Item -LiteralPath $setup,$zip | ForEach-Object {
    (Get-FileHash -LiteralPath $_.FullName).Hash.ToLowerInvariant() + '  ' + $_.Name
} | Set-Content -LiteralPath "$target\SHA256SUMS.txt" -Encoding utf8NoBOM
Write-Output "Verified local artifacts at $target. Review licensing and sign before public distribution."
