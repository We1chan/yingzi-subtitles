# Pinned upstream Windows x64 distributions. Only extracted runtime files go into a release.
function Get-NativeFile {
    param([string]$Cache, [string]$Name, [string]$Url, [string]$Sha)
    $file = Join-Path $Cache $Name
    if (Test-Path -LiteralPath $file) {
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Sha) {
            throw "Invalid SHA256 for $file. Remove the damaged cache file before retrying."
        }
        return $file
    }
    $part = "$file.part"
    Write-Host "Downloading $Name"
    & curl.exe -fL --retry 3 --connect-timeout 20 -C - -o $part $Url
    if ($LASTEXITCODE) { throw "Download failed for $Name. Run the command again to resume." }
    if ((Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash -ne $Sha) { throw "Invalid SHA256 for $part" }
    Move-Item -LiteralPath $part -Destination $file
    return $file
}

function Get-NativeArchive {
    param([string]$Cache, [string]$Name, [string]$Url, [string]$Sha, [string]$Folder)
    $out = Join-Path $Cache $Name
    $target = Join-Path $out $Folder
    $marker = Join-Path $out '.archive-sha256'
    if ((Test-Path -LiteralPath $target) -and (Test-Path -LiteralPath $marker) -and ((Get-Content -LiteralPath $marker -Raw).Trim() -eq $Sha)) { return $target }
    $archive = Get-NativeFile $Cache "$Name.zip" $Url $Sha
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    & tar.exe -xf $archive -C $out
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath $target)) { throw "Extraction failed for $Name" }
    Set-Content -LiteralPath $marker -Value $Sha -Encoding ascii
    return $target
}

function Get-NativeSdk {
    param([string]$Cache, [ValidateSet('cpu','cuda')][string]$Device)
    New-Item -ItemType Directory -Force -Path $Cache | Out-Null
    $torch = if ($Device -eq 'cuda') {
        Get-NativeArchive $Cache 'torchcuda' 'https://download.pytorch.org/libtorch/cu128/libtorch-win-shared-with-deps-2.8.0%2Bcu128.zip' '0F10AA195AA21D8CE3A907EE0EA2B4CBEBCCE8D49F70E2BAA4CEACD7BD274558' 'libtorch'
    } else {
        Get-NativeArchive $Cache 'torchcpu' 'https://download.pytorch.org/libtorch/cpu/libtorch-win-shared-with-deps-2.8.0%2Bcpu.zip' 'BF0079104E068DCBD60B2F8DE589DC725282CBE865A85016CC5B8AA46CAB519D' 'libtorch'
    }
    $ort = Get-NativeArchive $Cache 'ort' 'https://github.com/microsoft/onnxruntime/releases/download/v1.22.1/onnxruntime-win-x64-1.22.1.zip' '855276CD4BE3CDA14FE636C69EB038D75BF5BCD552BDA1193A5D79C51F436DFE' 'onnxruntime-win-x64-1.22.1'
    $ff = Get-NativeArchive $Cache 'ffmpeg' 'https://github.com/GyanD/codexffmpeg/releases/download/7.1.1/ffmpeg-7.1.1-essentials_build.zip' '04861D3339C5EBE38B56C19A15CF2C0CC97F5DE4FA8910E4D47E5E6404E4A2D4' 'ffmpeg-7.1.1-essentials_build'
    $null = Get-NativeFile $Cache 'json.hpp' 'https://raw.githubusercontent.com/nlohmann/json/v3.12.0/single_include/nlohmann/json.hpp' 'AAF127C04CB31C406E5B04A63F1AE89369FCCDE6D8FA7CDDA1ED4F32DFC5DE63'
    $null = Get-NativeFile $Cache 'silero_vad.onnx' 'https://raw.githubusercontent.com/snakers4/silero-vad/v6.2.1/src/silero_vad/data/silero_vad.onnx' '1A153A22F4509E292A94E67D6F9B85E8DEB25B4988682B7E174C65279D8788E3'
    $null = Get-NativeFile $Cache 'silero-LICENSE' 'https://raw.githubusercontent.com/snakers4/silero-vad/v6.2.1/LICENSE' '2E63E9A38B6E8FC0C7BC37CE174CACA1862870856C6DAF5697CFB785E925520B'
    $null = Get-NativeFile $Cache 'torch-LICENSE' 'https://raw.githubusercontent.com/pytorch/pytorch/v2.8.0/LICENSE' 'A8A2C6B67CF8A597FFAA5C82380A6BD1B82629C0417E00673D8013D662EB500A'
    $null = Get-NativeFile $Cache 'torch-NOTICE' 'https://raw.githubusercontent.com/pytorch/pytorch/v2.8.0/NOTICE' 'C2CC7BF0CAEC7652C2B460A8A470BEA1677F241E4AB8E431DF34CF17F5A9FEC0'
    return @{ Torch=$torch; Ort=$ort; FFmpeg=$ff; Cache=$Cache }
}
