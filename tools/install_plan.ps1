function Get-InstallPlan {
    param([string]$Root, [ValidateSet('original','online','local')][string]$Profile,
          [ValidateSet('auto','cpu','cuda')][string]$Device = 'auto')
    $gpu = @()
    if (Get-Command nvidia-smi -ErrorAction SilentlyContinue) {
        $gpu = @(& nvidia-smi --query-gpu=name,driver_version --format=csv,noheader 2>$null)
        if ($LASTEXITCODE -ne 0) { $gpu = @() }
    }
    $runtime = Join-Path $Root 'runtime-native\inference'
    $build = Join-Path $runtime 'build-device.txt'
    $source = Test-Path -LiteralPath (Join-Path $Root 'Cargo.toml')
    $hasBuild = (Test-Path -LiteralPath $build) -and (Test-Path -LiteralPath "$runtime\yingzi-infer.exe")
    $hasCuda = ($hasBuild -and (Get-Content -LiteralPath $build -Raw).Trim() -eq 'cuda') -or
        (!$hasBuild -and $source -and $env:CUDA_PATH -and (Test-Path -LiteralPath "$env:CUDA_PATH\include\cuda_runtime_api.h"))
    $selected = $Device
    if ($Device -eq 'auto') { $selected = if ($gpu.Count -and $hasCuda) { 'cuda' } else { 'cpu' } }
    $assets = @('asr', 'align', 'speaker')
    if ($Profile -eq 'local') { $assets += @('translate', 'runtime') }
    $requiredGB = 1.0
    if ($source -and !(Test-Path -LiteralPath $build)) {
        $requiredGB += if ($selected -eq 'cuda') { 18.0 } else { 6.0 }
    }
    if (!(Test-Path -LiteralPath (Join-Path $Root 'models\Qwen3-ASR-1.7B\.complete'))) { $requiredGB += 4.5 }
    if (!(Test-Path -LiteralPath (Join-Path $Root 'models\Qwen3-ForcedAligner-0.6B\.complete'))) { $requiredGB += 2.0 }
    if ($Profile -eq 'local') {
        if (!(Test-Path -LiteralPath (Join-Path $Root 'models\Qwen3-4B-Instruct-2507-Q4_K_M.gguf'))) { $requiredGB += 3.0 }
        if (!(Test-Path -LiteralPath (Join-Path $Root 'runtime\release.json'))) { $requiredGB += 3.0 }
    }
    $drive = New-Object System.IO.DriveInfo ([System.IO.Path]::GetPathRoot([System.IO.Path]::GetFullPath($Root)))
    [PSCustomObject]@{
        profile = $Profile
        device = $selected
        gpu = $gpu
        assets = $assets
        required_free_gb = $requiredGB
        available_gb = [Math]::Round($drive.AvailableFreeSpace / 1GB, 2)
        device_available = ($selected -ne 'cuda' -or ($gpu.Count -gt 0 -and $hasCuda))
    }
}
