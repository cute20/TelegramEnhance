param([switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").ProviderPath
$tools = Join-Path $root 'target\windows'
$output = Join-Path $root 'out-windows'

function Assert-LocalFolder([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        $item = Get-Item -LiteralPath $Path
        if (!$item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to write through a redirected folder: $Path"
        }
    }
    else { New-Item -ItemType Directory -Path $Path | Out-Null }
}

function Get-InstallerChecksum([string]$Path) {
    $hash = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $hash.Dispose() }
}

function Get-PinnedTool([string]$Name, [string]$Url, [string]$Hash) {
    $path = Join-Path $tools $Name
    if ((Test-Path -LiteralPath $path -PathType Leaf) -and (Get-InstallerChecksum $path) -eq $Hash) {
        return $path
    }
    Write-Host "Fetching $Name"
    $partial = Join-Path $tools ([Guid]::NewGuid().ToString('N') + '.partial')
    try {
        & curl.exe --fail --silent --show-error --retry 3 --proto '=https' --proto-redir '=https' -L $Url -o $partial
        if ($LASTEXITCODE -ne 0 -or (Get-InstallerChecksum $partial) -ne $Hash) {
            throw "Download or SHA-256 check failed for $Name"
        }
        Move-Item -LiteralPath $partial -Destination $path -Force
    }
    finally {
        if (Test-Path -LiteralPath $partial) { Remove-Item -LiteralPath $partial -Force }
    }
    return $path
}

Assert-LocalFolder (Join-Path $root 'target')
Assert-LocalFolder $tools
# Same NSIS toolchain as tauri-bundler. No global install or PATH change.
$archive = Get-PinnedTool 'nsis-3.13.zip' 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8'
Assert-LocalFolder "$tools\nsis-3.13"
& tar.exe -xf $archive -C $tools
if ($LASTEXITCODE -ne 0) { throw 'Could not extract NSIS' }
$compiler = Join-Path $tools 'nsis-3.13\makensis.exe'

# The signed Evergreen bootstrapper installs the current runtime if needed.
$bootstrapper = Get-PinnedTool 'MicrosoftEdgeWebview2Setup.exe' 'https://msedge.sf.dl.delivery.mp.microsoft.com/filestreamingservice/files/4bc20d94-f9f6-4fe1-bc75-0d3a6987e74e/MicrosoftEdgeWebview2Setup.exe' '8D44F412D5E751FA5B8C894C4454897F575A9BE2872D6A50A50DF41BF9639309'
if ($PrepareOnly) { return }

Assert-LocalFolder $output
$manifest = Get-Content -LiteralPath "$root\Cargo.toml" -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Expected a numeric Cargo version' }
$version = $Matches[1]
$config = Get-Content -LiteralPath "$root\tauri.conf.json" -Raw -Encoding UTF8 | ConvertFrom-Json
if ($config.identifier -notmatch '^[a-zA-Z0-9.-]+$') { throw 'Invalid desktop application identifier' }
$info = (Get-Item -LiteralPath "$root\target\release\telegram-enhance.exe").VersionInfo
if ($info.ProductName -ne $config.productName -or $info.ProductVersion -ne $version) {
    throw 'Build the current desktop release with build.cmd first.'
}
$filename = "TelegramEnhance_$($version)_x64-setup.exe"
$options = @('/NOCD', '/NOCONFIG', '/INPUTCHARSET', 'UTF8', '/WX', '/V2', "/DVERSION=$version", "/DAPP_ID=$($config.identifier)")
if ((rustc -vV) -match 'host: .*-windows-gnu') {
    if (!(Test-Path -LiteralPath "$root\target\release\WebView2Loader.dll" -PathType Leaf)) {
        throw 'Missing the GNU WebView2 loader'
    }
    $options += '/DWEBVIEW2_LOADER'
}
Push-Location -LiteralPath $root
try {
    & $compiler @options 'packaging\windows\setup.nsi'
    if ($LASTEXITCODE -ne 0) { throw "NSIS build failed with exit code $LASTEXITCODE" }
    Move-Item -LiteralPath "$tools\$filename" -Destination "$output\$filename" -Force
    Write-Host "Windows x64 installer: $output\$filename"
}
finally { Pop-Location }
