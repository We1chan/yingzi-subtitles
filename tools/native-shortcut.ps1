param([switch]$UpgradeOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root 'yingzi.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Build yingzi.exe first.' }
$desktop = [Environment]::GetFolderPath('Desktop')
$shell = New-Object -ComObject WScript.Shell
$path = Join-Path $desktop '映字 - 双语字幕.lnk'
if (Test-Path -LiteralPath $path) {
    $current = $shell.CreateShortcut($path)
    # Repair a broken launcher from this installation only.
    $old = $current.WorkingDirectory -eq $root -and
        $current.TargetPath.StartsWith(($root + '\'), [StringComparison]::OrdinalIgnoreCase) -and
        !(Test-Path -LiteralPath $current.TargetPath -PathType Leaf)
    if (-not $old -and $current.TargetPath -ne $exe) {
        if ($UpgradeOnly) { return }
        $path = Join-Path $desktop '映字.lnk'
        if ((Test-Path -LiteralPath $path) -and $shell.CreateShortcut($path).TargetPath -ne $exe) {
            throw 'The existing shortcut belongs to another installation.'
        }
    }
} elseif ($UpgradeOnly) { return }
$shortcut = $shell.CreateShortcut($path)
$shortcut.TargetPath = $exe
$shortcut.Arguments = ''
$shortcut.WorkingDirectory = $root
$shortcut.IconLocation = $exe + ',0'
$shortcut.Description = '映字 · 字幕工作台'
$shortcut.Save()
Write-Output $path
