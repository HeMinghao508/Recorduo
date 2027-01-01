#Requires -Version 7.2
[CmdletBinding(DefaultParameterSetName='Cached')]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$VerificationCache,
    [Parameter(ParameterSetName='Cached')][string]$Runtime,
    [Parameter(ParameterSetName='Network',Mandatory)][switch]$FetchRuntime
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$app = "$root\.local\native-app\target\release\recorduo-desktop.exe"
if (!(Test-Path -LiteralPath $app)) { throw 'Run packaging/build.ps1 first.' }
if (Test-Path -LiteralPath $Destination) { throw 'Supply a new output folder.' }
if (!$Runtime) { $Runtime = "$root\.local\runtime" }
$stage = [IO.Directory]::CreateDirectory($Destination).FullName
if ($VerificationCache) {
    if (Test-Path -LiteralPath $VerificationCache) { throw 'Use a fresh verification cache.' }
    $VerificationCache = [IO.Path]::GetFullPath($VerificationCache)
    if ($VerificationCache.StartsWith($stage + '\',[StringComparison]::OrdinalIgnoreCase)) {
        throw 'Runtime cache must be outside the payload.'
    }
}
function Get-Target([string]$name,[string]$base=$stage) {
    $path = [IO.Path]::GetFullPath((Join-Path $base $name))
    if (!$path.StartsWith($base + '\',[StringComparison]::OrdinalIgnoreCase) -or (Test-Path -LiteralPath $path)) {
        throw "Invalid or duplicate member: $name"
    }
    [void][IO.Directory]::CreateDirectory((Split-Path -Parent $path))
    return $path
}
function Assert-Digest([string]$path,[string]$expected) {
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $expected) { throw "SHA-256 mismatch: $path" }
}
# First-run assets are only used for smoke testing outside the release tree.
foreach ($pkg in Get-Content -Raw -LiteralPath "$PSScriptRoot\runtime.json" | ConvertFrom-Json) {
    $base = $stage
    if ($pkg.delivery -eq 'first-run') {
        if (!$VerificationCache) { continue }
        $base = $VerificationCache
    } elseif ($pkg.delivery -ne 'bundled') {
        throw 'Unreviewed runtime package.'
    }
    $archive = $null
    try {
        if ($FetchRuntime) {
            if (([uri]$pkg.url).Scheme -ne 'https') { throw 'HTTPS required.' }
            $cache = [IO.Directory]::CreateDirectory("$root\.local\downloads").FullName
            $file = Join-Path $cache $pkg.sha256
            if (!(Test-Path -LiteralPath $file)) {
                $temp = "$file.$([guid]::NewGuid()).part"
                Invoke-WebRequest -Uri $pkg.url -OutFile $temp -MaximumRetryCount 2
                Assert-Digest $temp $pkg.sha256
                [IO.File]::Move($temp,$file)
            }
            Assert-Digest $file $pkg.sha256
            if ((Get-Item -LiteralPath $file).Length -ne $pkg.bytes) { throw 'Archive length mismatch.' }
            $archive = [IO.Compression.ZipFile]::OpenRead($file)
        }
        foreach ($member in $pkg.files) {
            $target = Get-Target $member.file $base
            if ($archive) {
                $entry = $archive.GetEntry($member.entry)
                if (!$entry -or $entry.Length -ne $member.bytes) { throw "Unexpected member: $($member.entry)" }
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$target)
            } else {
                Copy-Item -LiteralPath (Join-Path $Runtime $member.file) -Destination $target
            }
            Assert-Digest $target $member.sha256
        }
    } finally { if ($archive) { $archive.Dispose() } }
}
foreach ($line in Get-Content -LiteralPath "$PSScriptRoot\resources.sha256") {
    if ($line -notmatch '^([a-fA-F0-9]{64})  ([^:]+)$') { throw "Invalid resource manifest row" }
    $hash,$rel = $Matches[1],$Matches[2]
    $target = Get-Target ($rel -replace '^assets/wallpapers/','Wallpapers/' -replace '^Program/','')
    Copy-Item -LiteralPath (Join-Path $root $rel) -Destination $target
    Assert-Digest $target $hash
}
Copy-Item -LiteralPath $app -Destination (Get-Target 'Recorduo.exe')
& "$PSScriptRoot\check-payload.ps1" -Directory $stage
Write-Output $stage
