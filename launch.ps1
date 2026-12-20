param([switch]$NoBrowser, [string]$DataDirectory)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$preferred = if (Test-Path -LiteralPath '.package') {
    (Get-Content -LiteralPath '.package' -Raw).Trim()
} else { 'out' }
$packages = if ($preferred -eq 'out-next') { 'out-next','out' } else { 'out','out-next' }
foreach ($name in $packages) {
    $folder = Join-Path $PSScriptRoot $name
    $program = Join-Path $folder 'TelegramEnhance.exe'
    if (!(Test-Path -LiteralPath $program -PathType Leaf)) { continue }
    $options = @{FilePath=$program; WorkingDirectory=$folder; WindowStyle='Hidden'}
    $parameters = @()
    if ($NoBrowser) { $parameters += '--no-browser' }
    if ($DataDirectory) {
        $fullPath = [IO.Path]::GetFullPath($DataDirectory)
        if ($fullPath.Contains('"')) { throw 'Invalid data directory' }
        $parameters += '--home'
        $parameters += '"' + $fullPath.TrimEnd('\') + '\."'
    }
    if ($parameters) { $options.ArgumentList = $parameters }
    Start-Process @options
    return
}
throw 'Run build.cmd to prepare the release.'
