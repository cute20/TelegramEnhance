# Pick up a Rust install from an existing shell after changing the user environment.
if (!(Get-Command cargo -ErrorAction SilentlyContinue)) {
    foreach ($variable in 'CARGO_HOME','RUSTUP_HOME') {
        $value = [Environment]::GetEnvironmentVariable($variable, 'User')
        if ($value) { [Environment]::SetEnvironmentVariable($variable, $value, 'Process') }
    }
    if ($env:CARGO_HOME -and (Test-Path "$env:CARGO_HOME\bin\cargo.exe")) {
        $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    }
}
