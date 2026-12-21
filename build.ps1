param([switch]$SkipTests, [switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
function Invoke-CheckedBuild {
    param([string]$Tool, [string[]]$Options)
    & $Tool @Options
    if ($LASTEXITCODE -ne 0) { throw "$Tool $Options failed with exit code $LASTEXITCODE" }
}
& "$PSScriptRoot\native.ps1"
if ($PrepareOnly) {
    Write-Host 'TDLib ready. Run cargo run --locked'
    return
}
if (!$SkipTests) {
    $oldNativeCheck = $env:REQUIRE_TDLIB
    try {
        $env:REQUIRE_TDLIB = '1'
        Invoke-CheckedBuild 'cargo' @('test','--locked')
    } finally { $env:REQUIRE_TDLIB = $oldNativeCheck }
}
Invoke-CheckedBuild 'cargo' @('build','--release','--locked')
& "$PSScriptRoot\packaging\windows\build.ps1"
