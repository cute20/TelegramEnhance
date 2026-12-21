param([switch]$SkipTests, [switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
function Invoke-CheckedBuild {
    param([string]$Tool, [string[]]$Options)
    & $Tool @Options
    if ($LASTEXITCODE -ne 0) { throw "$Tool $Options failed with exit code $LASTEXITCODE" }
}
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
& "$PSScriptRoot\packaging\windows\build.ps1"
