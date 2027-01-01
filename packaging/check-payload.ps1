# Audit the exact staged tree before creating either distribution.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
$root = (Get-Item -Force -LiteralPath $Directory).FullName.TrimEnd('\')
$allow = @{ 'Recorduo.exe' = $null }
$manifest = Get-Content -LiteralPath "$PSScriptRoot\runtime.json" -Raw | ConvertFrom-Json
foreach ($pkg in $manifest) {
    if ($pkg.delivery -eq 'first-run') { continue }
    if ($pkg.delivery -ne 'bundled') { throw 'Missing distribution decision.' }
    foreach ($member in $pkg.files) {
        if ($member.file -notmatch '^Speech/(ggml-(base-|cpu-)?whisper|whisper|onnxruntime)\.dll$') {
            throw "Unapproved native component: $($member.file)"
        }
        $allow.Add($member.file.Replace('/','\'),$member.sha256)
    }
}
if ($allow.Count -ne 6) { throw 'Review the speech runtime list.' }
foreach ($line in Get-Content -LiteralPath "$PSScriptRoot\resources.sha256") {
    if ($line -notmatch '^([a-fA-F0-9]{64})  ([^:]+)$') { throw 'Malformed resource manifest.' }
    $hash,$rel = $Matches[1],$Matches[2]
    if ($rel -notmatch '^(LICENSE|[A-Z_-]+\.md|Program/Recorduo\.ico|assets/wallpapers/Midnight\.jpg|licenses/[^/]+\.(txt|html|csv|md)|sources/Eigen-5\.0\.1/(Eigen\.zip|[^/]+\.(txt|md|patch|cmake)))$') {
        throw "Unreviewed resource: $rel"
    }
    $name = $rel -replace '^assets/wallpapers/','Wallpapers/' -replace '^Program/',''
    $allow.Add($name.Replace('/','\'),$hash)
}
$queue = [Collections.Generic.Queue[string]]::new()
$queue.Enqueue($root)
while ($queue.Count) {
    $dir = $queue.Dequeue()
    if ((Get-Item -Force -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link: $dir" }
    foreach ($file in Get-ChildItem -Force -LiteralPath $dir) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link: $($file.Name)" }
        if ($file.PSIsContainer) { $queue.Enqueue($file.FullName); continue }
        $name = $file.FullName.Substring($root.Length + 1)
        if (!$allow.ContainsKey($name)) { throw "File excluded from public packages: $name" }
        if ($allow[$name] -and (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $allow[$name]) {
            throw "Changed file: $name"
        }
        $allow.Remove($name)
    }
}
if ($allow.Count) { throw "Missing files: $($allow.Keys -join ', ')" }
