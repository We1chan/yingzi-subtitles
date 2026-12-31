param(
    [Alias('NativePackage')][switch]$Package,
    [switch]$McpOnly,
    [ValidateSet('auto','cpu','cuda')][string]$Device = 'auto'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location -LiteralPath $root
try {
    if ($Device -eq 'auto') {
        $Device = if ($env:CUDA_PATH -and (Test-Path "$env:CUDA_PATH\include\cuda_runtime_api.h")) { 'cuda' } else { 'cpu' }
    }
    if (Test-Path -LiteralPath '.cache\cargo\bin\cargo.exe') {
        $env:CARGO_HOME = Join-Path $root '.cache\cargo'
        $env:RUSTUP_HOME = Join-Path $root '.cache\rustup'
        $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    }
    $mingw = $env:MINGW_BIN
    if ($mingw -and !(Get-Command windres -ErrorAction SilentlyContinue) -and (Test-Path "$mingw\windres.exe")) { $env:PATH = "$mingw;$env:PATH" }
    if ($McpOnly) {
        if ($Package) { throw 'Use -McpOnly without -Package.' }
        & cargo build --locked --release --bin yingzi-mcp
        if ($LASTEXITCODE) { throw "Cargo failed ($LASTEXITCODE)" }
        Copy-Item -LiteralPath 'target\release\yingzi-mcp.exe' -Destination 'yingzi-mcp.exe' -Force
        return
    }
    & cargo build --locked --release --bins
    if ($LASTEXITCODE) { throw "Cargo failed ($LASTEXITCODE)" }
    & "$PSScriptRoot\build-inference.ps1" -Device $Device
    Copy-Item -LiteralPath 'target\release\yingzi.exe' -Destination 'yingzi.exe' -Force
    Copy-Item -LiteralPath 'target\release\yingzi-mcp.exe' -Destination 'yingzi-mcp.exe' -Force
    New-Item -ItemType Directory -Force -Path 'runtime' | Out-Null
    Copy-Item -LiteralPath 'docs\yingzi.ico' -Destination 'runtime\yingzi.ico' -Force
    if (!$Package) { return }

    # Only package named outputs. Never walk models, user settings, caches or projects.
    $files = @(
        'yingzi.exe','yingzi-mcp.exe','runtime/yingzi.ico','runtime-native/ffmpeg.exe','runtime-native/FFmpeg-license.txt',
        'runtime-native/inference/build-device.txt','README.md','RUST.md','VALIDATION.md','setup.cmd','setup-inference.cmd',
        'tools/setup.ps1','tools/setup-inference.ps1','tools/install_plan.ps1','tools/native-shortcut.ps1',
        'tools/register_project.ps1','docs/native-inference.md','docs/inference-performance.md','docs/mcp.md',
        'docs/native-measurements.json','docs/cuda-graph-measurements.json','docs/inference-measurements.json',
        'docs/rust-workbench.png','docs/rust-generation.png','docs/rust-projects.png','docs/rust-export.png'
    )
    $files += Get-Content -LiteralPath ".cache\native-$Device\runtime-files.txt"
    foreach ($name in @('torch-LICENSE','torch-NOTICE','silero-LICENSE','NOTICE.txt','onnxruntime-LICENSE','ThirdPartyNotices.txt')) {
        $files += "runtime-native/inference/licenses/$name"
    }
    $version = (Select-String -LiteralPath Cargo.toml -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
    $base = "Yingzi-$version-Windows-x64"
    if ($Device -eq 'cpu') { $base += '-CPU' }
    New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
    $zip = Join-Path $root "dist\$base.zip"
    $setup = Join-Path $root "dist\$base-Setup.exe"
    & tar.exe -a -cf $zip --options zip:compression-level=1 @files
    if ($LASTEXITCODE) { throw 'Could not create portable ZIP' }
    & rustc --edition=2021 -C opt-level=s -C strip=symbols tools\installer.rs -o $setup
    if ($LASTEXITCODE) { throw 'Could not build installer' }
    $output = [IO.File]::Open($setup, [IO.FileMode]::Append, [IO.FileAccess]::Write)
    try {
        $inputZip = [IO.File]::OpenRead($zip)
        try {
            $inputZip.CopyTo($output, 1048576)
            $output.Write([BitConverter]::GetBytes([int64]$inputZip.Length), 0, 8)
            $output.Write([Text.Encoding]::ASCII.GetBytes('YINGZI01'), 0, 8)
        } finally { $inputZip.Dispose() }
    } finally { $output.Dispose() }
    Get-FileHash -LiteralPath $zip,$setup
} finally { Pop-Location }
