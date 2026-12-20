$ErrorActionPreference = 'Stop'
$target = Join-Path $PSScriptRoot 'native'
New-Item -ItemType Directory -Path $target -Force | Out-Null
$archive = Join-Path $target 'win32-x64-0.1008072.0.tgz'
$source = 'https://registry.npmjs.org/@prebuilt-tdlib/win32-x64/-/win32-x64-0.1008072.0.tgz'
$expected = '+w/A+4wxkDUb0F6AZbqcV/pcQAdzyC6g1X605jMfr8xXS2AeN2Qz0MqIbzL7ZmRxdP8Vuqu8mOItSasn3SL4tA=='
# Pin both extracted files so future offline builds need no second copy of the archive.
function Get-NativeChecksum([string]$Path) {
    $hash = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($Path)
    try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') }
    finally { $stream.Dispose(); $hash.Dispose() }
}
function Test-NativeFiles {
    $dll = Join-Path $target 'tdjson.dll'
    $license = Join-Path $target 'LICENSE'
    return (Test-Path -LiteralPath $dll -PathType Leaf) -and
        (Test-Path -LiteralPath $license -PathType Leaf) -and
        (Get-NativeChecksum $dll) -eq '32A08A95422315259654EF8857C2CEBC419D8AFA3795AF105C84DCF778BF2501' -and
        (Get-NativeChecksum $license) -eq 'D3D2456F76414F2456104660EBD65AFF1C04CD7966B942BDABD63F3CDB316A38'
}
if (Test-NativeFiles) { return }
if (!(Test-Path $archive)) {
    curl.exe --fail --silent --show-error --retry 3 -L $source -o "$archive.partial"
    if ($LASTEXITCODE) {throw 'TDLib download failed'}
    Move-Item -LiteralPath "$archive.partial" -Destination $archive
}
$sha=[Security.Cryptography.SHA512]::Create()
try { $actual=[Convert]::ToBase64String($sha.ComputeHash([IO.File]::ReadAllBytes($archive))) } finally { $sha.Dispose() }
if ($actual -cne $expected) {throw "Untrusted TDLib archive in $target"}
tar.exe -xzf $archive -C $target --strip-components 1 package/tdjson.dll package/LICENSE
if ($LASTEXITCODE -or !(Test-NativeFiles)) {throw 'TDLib extraction or verification failed'}
Remove-Item -LiteralPath $archive
