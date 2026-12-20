param([switch]$SkipTests, [switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$out = Join-Path $PSScriptRoot 'out'
function Assert-ReleaseStopped {
    $running = @(Get-Process -Name TelegramEnhance -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Path)
    if ($running -contains (Join-Path $out 'TelegramEnhance.exe')) {
        throw 'Exit TelegramEnhance from the sidebar before rebuilding the release.'
    }
}
function Invoke-CheckedBuild {
    param([string]$Tool, [string[]]$Options)
    & $Tool @Options
    if ($LASTEXITCODE -ne 0) { throw "$Tool $Options failed with exit code $LASTEXITCODE" }
}
if (!$PrepareOnly) { Assert-ReleaseStopped }
& "$PSScriptRoot\native.ps1"
Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','install','--frozen-lockfile')
Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','build')
if ($PrepareOnly) {
    Write-Host 'Development assets ready. Run cargo run --locked'
    return
}
if (!$SkipTests) {
    Invoke-CheckedBuild 'pnpm.cmd' @('--dir','ui','test')
    $oldNativeCheck = $env:REQUIRE_TDLIB
    try {
        $env:REQUIRE_TDLIB = '1'
        Invoke-CheckedBuild 'cargo' @('test','--locked')
    } finally { $env:REQUIRE_TDLIB = $oldNativeCheck }
}
Invoke-CheckedBuild 'cargo' @('build','--release','--locked')
# Never replace a binary or a live UI used by a running local service.
Assert-ReleaseStopped
foreach ($folder in $out,"$out\ui","$out\ui\assets") {
    if ((Test-Path -LiteralPath $folder) -and ((Get-Item -LiteralPath $folder).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Refusing to write a redirected build output'
    }
}
New-Item -ItemType Directory -Path $out -Force | Out-Null
Copy-Item -LiteralPath 'target\release\telegram-enhance.exe' -Destination "$out\TelegramEnhance.exe" -Force
Copy-Item -LiteralPath 'native\tdjson.dll' -Destination $out -Force
Copy-Item -LiteralPath 'native\LICENSE' -Destination "$out\LICENSE-prebuilt-tdlib.txt" -Force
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
Write-Host "Ready: $out\TelegramEnhance.exe"
