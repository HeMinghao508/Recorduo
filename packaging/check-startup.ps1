#Requires -Version 7.2
# Pass a disposable, unpacked copy only. A smoke run writes its own profile.
param([Parameter(Mandatory)][string]$Directory,[Parameter(Mandatory)][string]$Components)
$ErrorActionPreference = 'Stop'
$homeDir = (Get-Item -LiteralPath $Directory).FullName
if ((Test-Path "$homeDir\smoke") -or (Test-Path "$homeDir\UserData")) { throw 'Use a fresh extracted copy.' }
$pins = Get-Content -Raw -LiteralPath "$PSScriptRoot\..\native\crates\runtime\src\pins.rs"
if ($pins -notmatch 'const VERSION: &str = "([a-zA-Z0-9.-]+)"') { throw 'Unknown component version.' }
$folder = if (Test-Path -LiteralPath "$homeDir\portable.flag") { 'UserData' } else { 'smoke\Recorduo-Rust' }
$cache = [IO.Directory]::CreateDirectory("$homeDir\$folder\Components\$($Matches[1])").FullName
foreach ($part in 'ffmpeg','SceneCompat') {
    Copy-Item -LiteralPath (Join-Path $Components $part) -Destination $cache -Recurse
}
$start = [Diagnostics.ProcessStartInfo]::new("$homeDir\Recorduo.exe",'--smoke')
$start.WorkingDirectory = $homeDir
$start.UseShellExecute = $false
$start.WindowStyle = 'Hidden'
$start.Environment['RECORDUO_STARTUP_ONLY'] = '1'
$start.Environment['PATH'] = "$env:SystemRoot\System32;$env:SystemRoot"
foreach ($name in @($start.Environment.Keys)) {
    if ($name -like 'MIO_*') { $start.Environment.Remove($name) | Out-Null }
}
$process = [Diagnostics.Process]::Start($start)
if (!$process.WaitForExit(25000)) { $process.Kill(); throw 'Smoke process timed out.' }
$proof = "$homeDir\smoke\startup-ok.txt"
if ($process.ExitCode -ne 0 -or !(Test-Path -LiteralPath $proof)) { throw "Startup failed ($($process.ExitCode)). See smoke/." }
Write-Output "Rendered with $(Get-Content -LiteralPath $proof -Raw)"
