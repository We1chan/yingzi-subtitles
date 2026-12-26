param([ValidateSet('original','online','local')][string]$Profile = 'original',
      [ValidateSet('auto','cpu','cuda')][string]$Device = 'auto',[switch]$PlanOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
. (Join-Path $PSScriptRoot 'install_plan.ps1')
$plan = Get-InstallPlan -Root $root -Profile $Profile -Device $Device
if ($PlanOnly) { $plan | ConvertTo-Json -Depth 4; return }
$plan | Format-List
if (!$plan.device_available) { throw 'No compatible CUDA build or GPU. Use -Device cpu.' }
if ($plan.available_gb -lt $plan.required_free_gb) { throw 'Insufficient disk space.' }
$exe = Join-Path $root 'yingzi.exe'
if ((Test-Path -LiteralPath (Join-Path $root 'Cargo.toml')) -and (!(Test-Path -LiteralPath $exe) -or !(Test-Path -LiteralPath "$root\runtime-native\inference\yingzi-infer.exe"))) {
    & "$PSScriptRoot\build-native.ps1" -Device $plan.device
}
if (!(Test-Path -LiteralPath $exe)) { throw 'Missing yingzi.exe. Extract or build the native application first.' }
Write-Host "Installing local models. Existing completed models will be reused."
$started = [datetime]::UtcNow
$proc = Start-Process -FilePath $exe -WorkingDirectory $root -WindowStyle Hidden -PassThru -Wait -ArgumentList @('--install-models','--profile',$Profile,'--device',$plan.device)
if ($proc.ExitCode -ne 0) {
    $log = Join-Path ([IO.Path]::GetTempPath()) 'yingzi-startup.log'
    if ((Test-Path -LiteralPath $log) -and (Get-Item -LiteralPath $log).LastWriteTimeUtc -ge $started.AddSeconds(-1)) {
        throw (Get-Content -LiteralPath $log -Raw -Encoding utf8)
    }
    throw "Model installation failed ($($proc.ExitCode)). Close Yingzi before retrying."
}
Write-Host 'Local models are ready.'
