param([switch]$Package)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location -LiteralPath $root
try {
    if (Test-Path -LiteralPath '.cache\cargo\bin\cargo.exe') {
        $env:CARGO_HOME = Join-Path $root '.cache\cargo'
        $env:RUSTUP_HOME = Join-Path $root '.cache\rustup'
        $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    }
    $mingw = $env:MINGW_BIN
    if ($mingw -and -not (Get-Command windres -ErrorAction SilentlyContinue) -and (Test-Path -LiteralPath "$mingw\windres.exe")) { $env:PATH = "$mingw;$env:PATH" }
    $ff = Get-ChildItem -LiteralPath '.venv\Lib\site-packages\imageio_ffmpeg\binaries' -Filter 'ffmpeg-win-x86_64-*.exe' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($ff) {
        New-Item -ItemType Directory -Force -Path runtime-native | Out-Null
        Copy-Item -LiteralPath $ff.FullName -Destination runtime-native\ffmpeg.exe -Force
    }
    if (-not (Test-Path -LiteralPath 'runtime-native\ffmpeg.exe')) { throw 'Install imageio-ffmpeg 0.6.0 in .venv or provide runtime-native/ffmpeg.exe with libass.' }
    cargo build --locked --release
    if ($LASTEXITCODE) { throw "Cargo failed ($LASTEXITCODE)" }
    Copy-Item -LiteralPath 'target\release\yingzi.exe' -Destination 'yingzi.exe' -Force
    if ($Package) {
        $version = (Select-String -LiteralPath Cargo.toml -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
        $base = "Yingzi-$version-Windows-x64"
        $stage = Join-Path $root ('.cache\package-' + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Force -Path "$stage\tools","$stage\runtime-native","$stage\runtime",'dist' | Out-Null
        # Explicit allowlist. No models, user configuration, logs, projects or exports.
        foreach ($file in @('yingzi.exe','runtime-native\ffmpeg.exe','RUST.md','setup-inference.cmd',
           'tools\inference.py','tools\cuda_decode.py','tools\setup-inference.ps1','tools\download_assets.py','tools\install_plan.ps1',
           'tools\fetch.ps1','tools\speaker-model.ps1','tools\native-shortcut.ps1',
           'tools\configure_install.py','tools\register_project.ps1','tools\setup.ps1','setup.cmd')) {
            Copy-Item -LiteralPath $file -Destination (Join-Path $stage $file)
        }
        Copy-Item -LiteralPath 'docs\yingzi.ico' -Destination "$stage\runtime\yingzi.ico"
        Get-Content -LiteralPath requirements-lock.txt | Where-Object { $_ -notmatch '^imageio-ffmpeg' } |
            Set-Content -LiteralPath "$stage\requirements-lock.txt" -Encoding ascii
        & '.\runtime-native\ffmpeg.exe' -hide_banner -L | Set-Content -LiteralPath "$stage\runtime-native\FFmpeg-license.txt" -Encoding utf8
        $notice = '.venv\Lib\site-packages\imageio_ffmpeg-0.6.0.dist-info\LICENSE'
        if (Test-Path -LiteralPath $notice) { Copy-Item -LiteralPath $notice -Destination "$stage\runtime-native\imageio-ffmpeg-license.txt" }
        $zip = Join-Path $root "dist\$base.zip"
        $env:YINGZI_PAYLOAD = $zip
        tar.exe -a -cf $zip -C $stage yingzi.exe runtime-native runtime tools requirements-lock.txt setup-inference.cmd setup.cmd RUST.md
        if ($LASTEXITCODE) { throw 'Could not create portable ZIP' }
        rustc --edition=2021 -C opt-level=s -C strip=symbols tools\installer.rs -o "dist\$base-Setup.exe"
        if ($LASTEXITCODE) { throw 'Could not build installer' }
        Get-FileHash -LiteralPath $zip,"dist\$base-Setup.exe"
    }
} finally {
    Pop-Location
}
