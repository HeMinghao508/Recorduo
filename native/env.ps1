# Offline Windows x64 GNU toolchain, scoped to this native project.
$ErrorActionPreference='Stop'
$NativeRoot=$PSScriptRoot
$MioRoot=Split-Path -Parent $NativeRoot
$local=Join-Path $MioRoot '.local'
$NativeWork=[IO.Directory]::CreateDirectory("$local/native-app").FullName
$env:CARGO_HOME="$local\cargo"
$env:CARGO_TARGET_DIR=[IO.Directory]::CreateDirectory("$NativeWork/target").FullName
$env:TEMP=$env:TMP=[IO.Directory]::CreateDirectory("$NativeWork/temp").FullName
if (!$env:RECORDUO_LLVM_BIN -and (Test-Path "$local\llvm-mingw-20261215-ucrt-x86_64\bin")) {
    $env:RECORDUO_LLVM_BIN="$local\llvm-mingw-20261215-ucrt-x86_64\bin"
}
if ($env:RECORDUO_LLVM_BIN) { $env:PATH="$env:RECORDUO_LLVM_BIN;$env:PATH" }
if (Test-Path "$local\rust\bin\rustc.exe") { $env:PATH="$local\rust\bin;$env:PATH" }
$sysroot = rustc --print sysroot
if ($LASTEXITCODE) { throw 'Install Rust for x86_64-pc-windows-gnu' }
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$sysroot\lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe"
$env:RUSTFLAGS="-C link-self-contained=yes -C linker-flavor=ld.lld"
$env:CARGO_BUILD_JOBS='8'
$env:CARGO_PROFILE_DEV_DEBUG='0'
$env:MIO_ORACLE_DIR="$local\oracle"
$env:MIO_FFMPEG_DIR="$MioRoot\Program\ffmpeg"
$env:MIO_TOUR_DIR="$MioRoot\Program\Tour"
