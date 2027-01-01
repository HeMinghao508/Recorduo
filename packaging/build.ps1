#Requires -Version 7.2
param([switch]$Fetch)
$ErrorActionPreference = 'Stop'
$source = Split-Path -Parent $PSScriptRoot
Push-Location $source
try {
    . "$source\native\env.ps1"
    if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-gnu') { throw 'Use a Windows x64 GNU Rust toolchain.' }
    foreach ($tool in 'windres.exe','clang.exe','llvm-ar.exe','cargo.exe') {
        [void](Get-Command $tool -CommandType Application)
    }
    if (!(Test-Path $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER)) { throw 'Missing rust-lld.' }
    $flags = @('-C','link-self-contained=yes','-C','linker-flavor=ld.lld',
        "--remap-path-prefix=$source=/recorduo", "--remap-path-prefix=$sysroot=/rust")
    if (Test-Path -LiteralPath '..\MacStyle UI Native') {
        $lib = (Get-Item -LiteralPath '..\MacStyle UI Native').FullName
        $flags += "--remap-path-prefix=$lib=/recorduo/shared/macstyle-native"
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $manifest = 'native\desktop\Cargo.toml'
    if ($Fetch) {
        cargo fetch --locked --manifest-path $manifest
        if ($LASTEXITCODE) { throw 'Could not fetch locked dependencies.' }
    }
    cargo build --frozen --release --manifest-path $manifest --bin recorduo-desktop
    if ($LASTEXITCODE) { throw 'Release build failed.' }
    Write-Output "$env:CARGO_TARGET_DIR\release\recorduo-desktop.exe"
} finally { Pop-Location }
