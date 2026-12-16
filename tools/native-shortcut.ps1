$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$desktop = [Environment]::GetFolderPath('Desktop')
$path = Join-Path $desktop (([string][char]0x6620)+[char]0x5b57+' Rust.lnk')
if (-not (Test-Path -LiteralPath $path)) {
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($path)
    $shortcut.TargetPath = Join-Path $root 'yingzi.exe'
    $shortcut.WorkingDirectory = $root
    $shortcut.IconLocation = (Join-Path $root 'runtime\yingzi.ico') + ',0'
    $shortcut.Save()
}
