param([ValidateSet('original','online','local')][string]$Profile = 'original',
      [ValidateSet('auto','cpu','cuda')][string]$Device = 'auto',[switch]$PlanOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
. (Join-Path $PSScriptRoot 'install_plan.ps1')
$plan = Get-InstallPlan -Root $root -Profile $Profile -Device $Device
$plan | Format-List
if ($PlanOnly) { return }
if (-not $plan.device_available) { throw 'NVIDIA device not found. Try -Device cpu.' }
if ($plan.available_gb -lt $plan.required_free_gb) { throw 'Insufficient disk space.' }
Push-Location -LiteralPath $root
try {
    $py = Join-Path $root '.venv\Scripts\python.exe'
    $env:UV_CACHE_DIR = Join-Path $root '.cache\uv'
    $env:PIP_CACHE_DIR = Join-Path $root '.cache\pip'
    New-Item -ItemType Directory -Path '.cache' -Force | Out-Null
    if (-not (Test-Path -LiteralPath $py)) {
        if (Get-Command uv -ErrorAction SilentlyContinue) { uv venv --python 3.12 .venv }
        elseif (Get-Command py -ErrorAction SilentlyContinue) { py -3.12 -m venv .venv }
        else { throw 'Install Python 3.12 (with py launcher) or uv first.' }
        if ($LASTEXITCODE) { throw 'Could not create .venv' }
    }
    & $py -c 'import sys; assert sys.version_info[:2] == (3,12)'
    if ($LASTEXITCODE) { throw 'Python 3.12 is required.' }
    & $py -m ensurepip --upgrade
    if ($LASTEXITCODE) { throw 'ensurepip failed' }
    & $py -m pip install @($plan.torch_packages) --index-url $plan.torch_index
    if ($LASTEXITCODE) { throw 'PyTorch installation failed' }
    Get-Content -LiteralPath requirements-lock.txt | Where-Object { $_ -notmatch '^(torch==|torchaudio==|imageio-ffmpeg)' } |
        Set-Content -LiteralPath '.cache\inference-lock.txt' -Encoding ascii
    & $py -m pip install -r .cache\inference-lock.txt --index-url https://pypi.org/simple
    if ($LASTEXITCODE) { throw 'Inference dependencies failed' }
    if ($plan.device -eq 'cuda') {
        & $py -c 'import torch; assert torch.cuda.is_available()'
        if ($LASTEXITCODE) { throw 'CUDA is unavailable. Check the driver or install with -Device cpu.' }
    }
    if (Test-Path -LiteralPath 'Cargo.toml') {
        & $py -m pip install imageio-ffmpeg==0.6.0 --index-url https://pypi.org/simple
        if ($LASTEXITCODE) { throw 'Cannot install FFmpeg for the native build.' }
    }
    & $py -m pip check
    if ($LASTEXITCODE) { throw 'Dependency verification failed' }
    & $py -B tools\download_assets.py @($plan.assets)
    if ($LASTEXITCODE) { throw 'Model download failed' }
    & "$PSScriptRoot\speaker-model.ps1"
    & $py -B tools\configure_install.py --profile $Profile --device $plan.device
    if ($LASTEXITCODE) { throw 'Could not save installation options.' }
    Write-Host 'Local inference is ready.'
} finally {
    Pop-Location
}
