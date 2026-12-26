$ErrorActionPreference = 'Stop'
$yingziRoot = Split-Path $PSScriptRoot -Parent
$yingziExe = Join-Path $yingziRoot 'yingzi.exe'
if (-not (Test-Path -LiteralPath $yingziExe -PathType Leaf)) { throw 'Run setup.cmd first.' }
$yingziClasses = 'HKCU:\Software\Classes'
$yingziAssociation = Join-Path $yingziClasses '.yingziproj'
$yingziProgram = Join-Path $yingziClasses 'Yingzi.Project'
New-Item -Path $yingziAssociation -Force | Out-Null
Set-Item -LiteralPath $yingziAssociation -Value 'Yingzi.Project'
New-Item -Path $yingziProgram -Force | Out-Null
Set-Item -LiteralPath $yingziProgram -Value 'Yingzi subtitle project'
$yingziIcon = Join-Path $yingziProgram 'DefaultIcon'
New-Item -Path $yingziIcon -Force | Out-Null
Set-Item -LiteralPath $yingziIcon -Value ('"' + $yingziExe + '",0')
$yingziCommand = Join-Path $yingziProgram 'shell\open\command'
New-Item -Path $yingziCommand -Force | Out-Null
Set-Item -LiteralPath $yingziCommand -Value ('"' + $yingziExe + '" "%1"')
if (-not ('Desktop.YingziAssociation' -as [type])) {
    Add-Type -Name YingziAssociation -Namespace Desktop -MemberDefinition '[System.Runtime.InteropServices.DllImport("shell32.dll")] public static extern void SHChangeNotify(int eventId, uint flags, System.IntPtr item1, System.IntPtr item2);'
}
[Desktop.YingziAssociation]::SHChangeNotify(0x08000000, 0, [IntPtr]::Zero, [IntPtr]::Zero)
Write-Output '.yingziproj files now open with Yingzi for the current Windows user.'
