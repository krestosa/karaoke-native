$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "Rust build failed: $LASTEXITCODE" }
    dotnet publish ui/Karaoke.csproj -c Release -r win-x64 -o target/winui-publish
    if ($LASTEXITCODE -ne 0) { throw "WinUI publish failed: $LASTEXITCODE" }
    $files = @(Get-ChildItem target/winui-publish -File)
    if ($files.Count -ne 1 -or $files[0].Name -ne 'Karaoke.exe') { throw 'Expected one self-contained EXE' }
    $files[0] | Select-Object FullName, Length
} finally { Pop-Location }
