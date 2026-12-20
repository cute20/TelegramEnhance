param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
. "$PSScriptRoot\tools.ps1"
function Invoke-CheckedBuild {
    param([string]$Tool, [string[]]$Options)
    & $Tool @Options
    if ($LASTEXITCODE -ne 0) { throw "$Tool $Options failed with exit code $LASTEXITCODE" }
}
& "$PSScriptRoot\native.ps1"
Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','install','--frozen-lockfile')
if (!$SkipTests) {
    Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','test')
    $oldNativeCheck = $env:REQUIRE_TDLIB
    try {
        $env:REQUIRE_TDLIB = '1'
        Invoke-CheckedBuild 'cargo' @('test','--locked')
    } finally { $env:REQUIRE_TDLIB = $oldNativeCheck }
}
Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','build')
Invoke-CheckedBuild 'cargo' @('build','--release','--locked')
# Never replace a binary or a live UI used by a running local service.
$running = @(Get-Process -Name TelegramEnhance -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Path)
$package = 'out'
if ($running -contains (Join-Path $PSScriptRoot 'out\TelegramEnhance.exe')) {
    $package = 'out-next'
}
$out = Join-Path $PSScriptRoot $package
if ($running -contains (Join-Path $out 'TelegramEnhance.exe')) {throw 'Both packages are in use'}
foreach ($folder in $out,"$out\ui","$out\ui\assets") {
    if ((Test-Path -LiteralPath $folder) -and ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Refusing to write a redirected build output'
    }
}
New-Item -ItemType Directory -Path $out -Force | Out-Null
Copy-Item -LiteralPath 'target\release\telegram-enhance.exe' -Destination "$out\TelegramEnhance.exe" -Force
Copy-Item -LiteralPath 'native\tdjson.dll' -Destination $out -Force
Copy-Item -LiteralPath 'native\package\LICENSE' -Destination "$out\LICENSE-prebuilt-tdlib.txt" -Force
Copy-Item -LiteralPath 'LICENSE' -Destination "$out\LICENSE.txt" -Force
Copy-Item -LiteralPath 'NOTICE.md','README.md','API.md' -Destination $out -Force
New-Item -ItemType Directory -Path "$out\ui" -Force | Out-Null
Copy-Item -Path 'ui\dist\*' -Destination "$out\ui" -Recurse -Force
# Retire only obsolete Vite bundles inside the generated directory.
$assets = Join-Path $out 'ui\assets'
Get-ChildItem -LiteralPath $assets -File | Where-Object {
    $_.Name -match '^index-[a-z0-9_-]+\.(js|css)$' -and
    !(Test-Path -LiteralPath (Join-Path 'ui\dist\assets' $_.Name))
} | ForEach-Object { Remove-Item -LiteralPath $_.FullName }
Set-Content -LiteralPath (Join-Path $PSScriptRoot '.package') -Value $package -Encoding Ascii
Write-Host "Ready: $out\TelegramEnhance.exe"
