$ErrorActionPreference = 'Stop'
$target = Join-Path $PSScriptRoot 'native'
New-Item -ItemType Directory -Path $target -Force | Out-Null
$archive = Join-Path $target 'win32-x64-0.1008072.0.tgz'
$source = 'https://registry.npmjs.org/@prebuilt-tdlib/win32-x64/-/win32-x64-0.1008072.0.tgz'
$expected = '+w/A+4wxkDUb0F6AZbqcV/pcQAdzyC6g1X605jMfr8xXS2AeN2Qz0MqIbzL7ZmRxdP8Vuqu8mOItSasn3SL4tA=='
if (!(Test-Path $archive)) {
    curl.exe --fail --silent --show-error --retry 3 -L $source -o "$archive.partial"
    if ($LASTEXITCODE) {throw 'TDLib download failed'}
    Move-Item -LiteralPath "$archive.partial" -Destination $archive
}
$sha=[Security.Cryptography.SHA512]::Create()
try { $actual=[Convert]::ToBase64String($sha.ComputeHash([IO.File]::ReadAllBytes($archive))) } finally { $sha.Dispose() }
if ($actual -cne $expected) {throw "Untrusted TDLib archive in $target"}
tar.exe -xzf $archive -C $target
if ($LASTEXITCODE) {throw 'TDLib extraction failed'}
$lib = Get-ChildItem -Path "$target\package" -File -Recurse -Filter '*.dll' | Select-Object -First 1
if (!$lib) {throw 'Missing TDLib DLL'}
Copy-Item -LiteralPath $lib.FullName -Destination "$target\tdjson.dll" -Force
