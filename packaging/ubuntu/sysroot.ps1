# Link the Rust GTK/WebKit bindings against real Jammy amd64 libraries.
# These are only linker inputs. Ubuntu supplies current versions at runtime.
$pkgConf = Get-Archive 'pkgconf-3.0.9.tar.zst' 'https://repo.msys2.org/mingw/mingw64/mingw-w64-x86_64-pkgconf-1~3.0.9-1-any.pkg.tar.zst' '493f658b5bf66df7d7be4e47b5e14ef360029dd111ad329b8247018ff513d455'
Invoke-BuildStep 'tar.exe' @('-xf',$pkgConf,'-C',$tools,'mingw64/bin/pkg-config.exe','mingw64/bin/libpkgconf-8.dll')
$cache = Join-Path $tools 'jammy'
$libDir = Join-Path $cache 'lib'
$pcDir = Join-Path $cache 'pkgconfig'
foreach ($folder in $cache, $libDir, $pcDir) {
    Initialize-BuildDirectory $folder
}
$libPath = $libDir.Replace('\','/').Replace(' ','\ ')
# Pinned packages in jammy-updates can disappear from the rolling mirrors.
$snapshot = 'https://snapshot.ubuntu.com/ubuntu/20260201T000000Z'
foreach ($pkg in (Import-Csv -LiteralPath "$PSScriptRoot\jammy.csv")) {
    $file = [IO.Path]::GetFileName($pkg.file)
    $version = ($file.Split('_')[1] -split '[-+]')[0]
    $deb = Get-Archive "jammy\$file" "$snapshot/$($pkg.file)" $pkg.sha256
    Invoke-BuildStep 'tar.exe' @('-xf',$deb,'-C',$cache,'data.tar.zst')
    $data = Join-Path $cache 'data.tar.zst'
    $entries = Invoke-BuildStep 'tar.exe' @('-tf',$data)
    foreach ($binding in $pkg.libraries.Split(' ')) {
        $module = $binding.Split(':')[0]
        $lib = $binding.Split(':')[-1]
        # Only extract regular versioned objects. Avoid creating symlinks on Windows.
        $pattern = '^\./(?:usr/)?lib/x86_64-linux-gnu/lib' + [regex]::Escape($lib) + '\.so\.\d+\.\d+\.\d+$'
        $members = @($entries -match $pattern)
        if ($members.Count -ne 1) { throw "Missing or ambiguous library $lib in $file" }
        $strip = $members[0].Split('/').Count - 1
        Invoke-BuildStep 'tar.exe' @('-xf',$data,'-C',$libDir,"--strip-components=$strip",$members[0])
        Move-Item -LiteralPath (Join-Path $libDir ([IO.Path]::GetFileName($members[0]))) -Destination "$libDir\lib$lib.so" -Force
        # Rust bindings need linker flags, the package version and GDK backends, no C headers.
        $pc = @"
Name: $module
Description: Ubuntu Jammy $module
Version: $version
Libs: -L$libPath -l$lib
"@
        if ($module -eq 'gdk-3.0') { $pc = 'targets=x11 wayland broadway' + [Environment]::NewLine + $pc }
        [IO.File]::WriteAllText("$pcDir\$module.pc", $pc + [Environment]::NewLine)
    }
    Remove-Item -LiteralPath $data
}
$env:PKG_CONFIG_x86_64_unknown_linux_gnu = "$tools\mingw64\bin\pkg-config.exe"
$env:PKG_CONFIG_ALLOW_CROSS_x86_64_unknown_linux_gnu = '1'
$env:PKG_CONFIG_LIBDIR_x86_64_unknown_linux_gnu = $pcDir
$env:PKG_CONFIG_PATH_x86_64_unknown_linux_gnu = $pcDir
