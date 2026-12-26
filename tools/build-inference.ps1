# Build from an x64 MSVC developer PowerShell. CUDA builds also support CPU execution.
param(
    [ValidateSet('cpu','cuda')][string]$Device = 'cuda',
    [string]$Destination = 'runtime-native',
    [string]$SdkCache = $env:YINGZI_SDK_CACHE
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Push-Location -LiteralPath $root
try {
    . (Join-Path $PSScriptRoot 'native-deps.ps1')
    if (!$SdkCache) { $SdkCache = Join-Path $root '.cache\sdk' }
    if (!(Get-Command cl.exe -ErrorAction SilentlyContinue)) { throw 'Start an x64 MSVC developer shell first.' }
    $flags = @('/nologo','/MD','/O2','/EHsc','/utf-8','/std:c++17','/bigobj','/LD','/DNOMINMAX','/DWIN32_LEAN_AND_MEAN')
    $libraries = @('torch_cpu.lib','c10.lib')
    if ($Device -eq 'cuda') {
        if (!$env:CUDA_PATH -or !(Test-Path "$env:CUDA_PATH\include\cuda_runtime_api.h")) {
            throw 'Set CUDA_PATH to CUDA Toolkit 12.8 or specify -Device cpu.'
        }
        $flags += @('/DYINGZI_CUDA',"/I$env:CUDA_PATH\include")
        $libraries += @("/LIBPATH:$env:CUDA_PATH\lib\x64",'torch_cuda.lib','c10_cuda.lib','cudart.lib')
    }
    if (Test-Path '.cache\cargo\bin\cargo.exe') {
        $env:CARGO_HOME = Join-Path $root '.cache\cargo'
        $env:RUSTUP_HOME = Join-Path $root '.cache\rustup'
        $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    }
    & cargo build --locked --release --bin yingzi-infer
    if ($LASTEXITCODE) { throw 'Rust worker build failed' }
    $sdk = Get-NativeSdk $SdkCache $Device
    $torch = $sdk.Torch
    $ort = $sdk.Ort
    $build = ".cache\native-$Device"
    $out = Join-Path $Destination 'inference'
    $notices = Join-Path $out 'licenses'
    New-Item -ItemType Directory -Force -Path $build,$notices | Out-Null
    & cl.exe @flags "/I$torch\include" "/I$ort\include" "/I$SdkCache" "/Fo$build\inference.obj" native\inference.cpp /link "/OUT:$build\yingzi_torch.dll" "/IMPLIB:$build\yingzi_torch.lib" "/LIBPATH:$torch\lib" @libraries
    if ($LASTEXITCODE) { throw 'C++ inference build failed' }

    # Materialize a fresh package from the SDK, never from the user's live installation.
    $files = @(Get-ChildItem -LiteralPath "$torch\lib" -File -Filter '*.dll')
    $files += Get-Item -LiteralPath "$ort\lib\onnxruntime.dll","$ort\lib\onnxruntime_providers_shared.dll","$SdkCache\silero_vad.onnx","$build\yingzi_torch.dll","target\release\yingzi-infer.exe"
    foreach ($file in $files) {
        $target = Join-Path $out $file.Name
        if (!(Test-Path -LiteralPath $target) -or (Get-Item -LiteralPath $target).LastWriteTimeUtc -ne $file.LastWriteTimeUtc -or (Get-Item -LiteralPath $target).Length -ne $file.Length) {
            Copy-Item -LiteralPath $file.FullName -Destination $target -Force
        }
    }
    Copy-Item -LiteralPath "$SdkCache\torch-LICENSE","$SdkCache\torch-NOTICE","$SdkCache\silero-LICENSE","native\NOTICE.txt" -Destination $notices -Force
    Copy-Item -LiteralPath "$ort\LICENSE" -Destination "$notices\onnxruntime-LICENSE" -Force
    Copy-Item -LiteralPath "$ort\ThirdPartyNotices.txt" -Destination $notices -Force
    Copy-Item -LiteralPath "$($sdk.FFmpeg)\bin\ffmpeg.exe" -Destination "$Destination\ffmpeg.exe" -Force
    Copy-Item -LiteralPath "$($sdk.FFmpeg)\LICENSE" -Destination "$Destination\FFmpeg-license.txt" -Force
    Set-Content -LiteralPath "$out\build-device.txt" -Encoding ascii -Value $Device
    $files | ForEach-Object { "runtime-native/inference/$($_.Name)" } |
        Set-Content -LiteralPath "$build\runtime-files.txt" -Encoding ascii
} finally { Pop-Location }
