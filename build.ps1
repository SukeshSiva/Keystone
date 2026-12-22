$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'

if (-not (Test-Path $csc)) {
    throw "csc.exe not found at $csc"
}

$outExe = Join-Path $scriptDir 'Keystone.exe'
$iconPath = Join-Path $scriptDir 'assets\keystone.ico'
$sources = @(
    (Join-Path $scriptDir 'Theme.cs'),
    (Join-Path $scriptDir 'AppConfig.cs'),
    (Join-Path $scriptDir 'DisplayManager.cs'),
    (Join-Path $scriptDir 'HyperKeyEngine.cs'),
    (Join-Path $scriptDir 'KeepAwakeEngine.cs'),
    (Join-Path $scriptDir 'PresetEditorForm.cs'),
    (Join-Path $scriptDir 'AppShortcutEditorForm.cs'),
    (Join-Path $scriptDir 'ExclusionPickerForm.cs'),
    (Join-Path $scriptDir 'MainForm.cs'),
    (Join-Path $scriptDir 'Program.cs')
)
$manifest = Join-Path $scriptDir 'app.manifest'

$extra = @()
if (Test-Path $iconPath) {
    $extra += "/win32icon:$iconPath"
}

& $csc /nologo /target:winexe /optimize+ /platform:anycpu `
    /win32manifest:$manifest `
    @extra `
    /out:$outExe `
    /r:System.dll `
    /r:System.Core.dll `
    /r:System.Drawing.dll `
    /r:System.Windows.Forms.dll `
    /r:System.Xml.dll `
    $sources

if ($LASTEXITCODE -ne 0) {
    throw "Build failed with exit code $LASTEXITCODE"
}

$sizeKB = [Math]::Round((Get-Item $outExe).Length / 1KB, 1)
Write-Host "Built $outExe ($sizeKB KB)"