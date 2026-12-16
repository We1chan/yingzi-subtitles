$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$models = Join-Path $root "models"
New-Item -Path $models -ItemType Directory -Force | Out-Null
$target = Join-Path $models "speaker.onnx"
$digest = '53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b'
if (Test-Path -LiteralPath $target) {
    if ((Get-FileHash -LiteralPath $target).Hash -eq $digest) {return}
    throw "A different speaker model exists. Keep it or move it first."
}
$url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx'
$partial = "$target.part"
curl.exe --fail --location --silent --show-error --retry 2 --max-time 180 $url -o $partial
if ($LASTEXITCODE -ne 0 -or (Get-FileHash -LiteralPath $partial).Hash -ne $digest) { throw "Speaker model download failed or SHA-256 mismatch" }
Move-Item -LiteralPath $partial -Destination $target
