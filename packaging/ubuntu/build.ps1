# Cross-build Ubuntu Desktop amd64 on Windows. All build tools stay in target.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").ProviderPath
Set-Location -LiteralPath $root
$targetRoot = Join-Path $root 'target'
$tools = Join-Path $targetRoot 'ubuntu'
$env:CARGO_TARGET_DIR = Join-Path $tools 'cargo'
$out = Join-Path $root 'out-ubuntu'
function Initialize-BuildDirectory([string]$folder) {
    if ((Test-Path -LiteralPath $folder) -and
        ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Refusing to write through a redirected folder: $folder"
    }
    New-Item -ItemType Directory -Path $folder -Force | Out-Null
}
foreach ($folder in $targetRoot, $tools, $env:CARGO_TARGET_DIR, $out) {
    Initialize-BuildDirectory $folder
}

function Invoke-BuildStep([string]$Tool, [string[]]$Options) {
    & $Tool @Options
    if ($LASTEXITCODE -ne 0) { throw "$Tool $Options failed with exit code $LASTEXITCODE" }
}

function Get-Digest([string]$Path) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
    $hash = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $hash.Dispose() }
}

function Get-Archive([string]$Name, [string]$Url, [string]$Checksum) {
    $path = Join-Path $tools $Name
    if ((Get-Digest $path) -ne $Checksum) {
        Write-Host "Fetching $Name"
        Invoke-BuildStep 'curl.exe' @('--fail','--silent','--show-error','--retry','3',
            '--proto','=https','--proto-redir','=https','-L',$Url,'-o',"$path.partial")
        if ((Get-Digest "$path.partial") -ne $Checksum) { throw "Checksum mismatch for $Name" }
        Move-Item -LiteralPath "$path.partial" -Destination $path -Force
    }
    return $path
}

$target = 'x86_64-unknown-linux-gnu'
$meta = Invoke-BuildStep 'cargo' @('metadata','--no-deps','--locked','--format-version','1') | ConvertFrom-Json
$env:APP_VERSION = $meta.packages[0].version
if ($env:APP_VERSION -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a numeric Cargo release version' }
Invoke-BuildStep 'rustup' @('target','add',$target)

$zig = Get-Archive 'zig-0.14.1.whl' 'https://files.pythonhosted.org/packages/9d/53/b15661c6f4442c0e1ec1223c17f7a47e5cc108cb171bbdadbc675479582d/ziglang-0.14.1-py3-none-win_amd64.whl' 'e4f7e089a44d5ce34181853a90cdb8456e63c6640f5d44b844a117055326c375'
$cross = Get-Archive 'cargo-zigbuild-0.25.1.zip' 'https://github.com/rust-cross/cargo-zigbuild/releases/download/v0.25.1/cargo-zigbuild-x86_64-pc-windows-msvc.zip' '41f3d0b3c155c14d601e2c7a599b588de9e5b7a7ba57021a789d6b5164ba255a'
$nfpm = Get-Archive 'nfpm-2.49.2.zip' 'https://github.com/goreleaser/nfpm/releases/download/v2.49.2/nfpm_2.49.2_Windows_x86_64.zip' 'bff0281ea31e9606b203809750309073b7a721bac09e6d866b9b917125c73aa0'
$tdlib = Get-Archive 'tdlib.tgz' 'https://registry.npmjs.org/@prebuilt-tdlib/linux-x64-glibc/-/linux-x64-glibc-0.1008072.0.tgz' '78da56a1ce83b61f2a10047ad0ed26fcfba5e623e935b6ef4a3a9e6c0c061051'

if ((Get-Digest "$tools\ziglang\zig.exe") -ne '1ddf230367e07738c4a769eae66c1db7469e37bd520e81c86356453d0db2b9fd' -or
    !(Test-Path -LiteralPath "$tools\ziglang\lib\std\std.zig")) {
    Invoke-BuildStep 'tar.exe' @('-xf',$zig,'-C',$tools,'ziglang')
}
Invoke-BuildStep 'tar.exe' @('-xf',$cross,'-C',$tools,'cargo-zigbuild.exe')
Invoke-BuildStep 'tar.exe' @('-xf',$nfpm,'-C',$tools,'nfpm.exe')
Invoke-BuildStep 'tar.exe' @('-xf',$tdlib,'-C',$tools,'package/libtdjson.so','package/LICENSE')

$env:PATH = "$tools\ziglang;$tools;$env:PATH"
$env:CARGO_ZIGBUILD_CACHE_DIR = "$tools\zigbuild"
$env:ZIG_GLOBAL_CACHE_DIR = "$tools\zig-cache"
. "$PSScriptRoot\sysroot.ps1"

# Tauri embeds ui/dist in the release binary.
Invoke-BuildStep 'pnpm.cmd' @('--dir','ui','install','--frozen-lockfile')
Invoke-BuildStep 'pnpm.cmd' @('--dir','ui','build')
Invoke-BuildStep 'cargo' @('zigbuild','--release','--locked','--target',"$target.2.35")

$name = "telegram-enhance_$($env:APP_VERSION)-1_amd64.deb"
Invoke-BuildStep "$tools\nfpm.exe" @('package','--packager','deb','--config',"$PSScriptRoot\nfpm.yaml",'--target',"$tools\$name")
Move-Item -LiteralPath "$tools\$name" -Destination "$out\$name" -Force
Write-Host "Ubuntu Desktop amd64: $out\$name"
