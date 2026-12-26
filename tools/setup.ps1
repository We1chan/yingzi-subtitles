param([ValidateSet('original','online','local')][string]$Profile,
      [ValidateSet('auto','cpu','cuda')][string]$Device = 'auto', [switch]$PlanOnly)
$ErrorActionPreference = 'Stop'
$asrRoot = Split-Path $PSScriptRoot -Parent
. (Join-Path $PSScriptRoot 'install_plan.ps1')
if (-not $Profile) {
    if ($PlanOnly) { $Profile = 'local' }
    else {
        Write-Host '请选择安装用途（以后可在管理模型中补齐）：'
        Write-Host '1. 仅原文字幕：下载识别和对齐模型'
        Write-Host '2. 在线翻译：识别与对齐在本机，翻译使用你配置的 API'
        Write-Host '3. 完全本地：额外下载翻译模型和翻译引擎'
        $asrChoice = Read-Host '输入 1 / 2 / 3（回车选择 1）'
        $Profile = switch ($asrChoice.Trim()) { '' { 'original' } '1' { 'original' } '2' { 'online' } '3' { 'local' } default { throw '请输入 1、2 或 3，再运行安装。' } }
    }
}
$asrPlan = Get-InstallPlan -Root $asrRoot -Profile $Profile -Device $Device
if ($PlanOnly) { $asrPlan | ConvertTo-Json -Depth 4; exit 0 }
& (Join-Path $PSScriptRoot 'setup-inference.ps1') -Profile $Profile -Device $Device
$exe = Join-Path $asrRoot 'yingzi.exe'
if (Test-Path -LiteralPath (Join-Path $asrRoot 'Cargo.toml')) {
    & (Join-Path $PSScriptRoot 'build-native.ps1')
}
if (-not (Test-Path -LiteralPath $exe)) { throw '找不到 yingzi.exe。请重新解压程序或从源码构建。' }
& (Join-Path $PSScriptRoot 'native-shortcut.ps1')
& (Join-Path $PSScriptRoot 'register_project.ps1')
Write-Host '已完成安装，可从桌面或安装目录打开映字。' -ForegroundColor Green
