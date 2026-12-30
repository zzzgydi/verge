# Run only on a fresh CI runner. Never upgrade or remove an existing user installation.
param([Parameter(Mandatory)][ValidateSet('x86_64', 'arm64')][string]$Arch)
$ErrorActionPreference = 'Stop'
$Name = "Verge-windows-$Arch"
$Setup = (Resolve-Path "dist\$Name-setup.exe").Path
$App = Join-Path $env:LOCALAPPDATA 'Programs\Verge'
if (-not $env:GITHUB_ACTIONS -or (Test-Path -LiteralPath $App)) { throw 'Expected a clean runner' }
foreach ($Asset in @("dist\$Name.zip", $Setup)) {
    $Hash = (Get-FileHash -LiteralPath $Asset).Hash
    $Expected = "$Hash  $(Split-Path -Leaf $Asset)"
    if ((Get-Content -LiteralPath "$Asset.sha256" -Raw).Trim() -ne $Expected) {
        throw "Invalid checksum for $Asset"
    }
}
$Temp = Join-Path $env:RUNNER_TEMP 'verge-zip'
Expand-Archive -LiteralPath "dist\$Name.zip" -DestinationPath $Temp
$Files = Get-ChildItem -LiteralPath "dist\$Name" -Recurse -File
function Test-VergePayload([string]$Root) {
    foreach ($File in $Files) {
        $Relative = [IO.Path]::GetRelativePath((Resolve-Path "dist\$Name").Path, $File.FullName)
        $Copy = Join-Path $Root $Relative
        if ((Get-FileHash -LiteralPath $Copy).Hash -ne (Get-FileHash -LiteralPath $File.FullName).Hash) {
            throw "Payload mismatch: $Relative"
        }
    }
}
Test-VergePayload (Join-Path $Temp $Name)
# Both ZIP and Setup launch the same GUI executable. A console subsystem
# creates a terminal before any Rust startup code can hide it.
$Exe = Join-Path $Temp "$Name\verge-gpui.exe"
$Bytes = [IO.File]::ReadAllBytes($Exe)
$PeOffset = [BitConverter]::ToInt32($Bytes, 0x3c)
if ([BitConverter]::ToUInt16($Bytes, $PeOffset + 24 + 68) -ne 2) {
    throw 'Expected IMAGE_SUBSYSTEM_WINDOWS_GUI'
}
$HelpText = & $Exe cli --help | Out-String
if ($LASTEXITCODE -ne 0 -or $HelpText -notmatch 'Usage: verge-gpui cli') {
    throw 'Redirected CLI output is unavailable'
}
$Run = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run'
$Approved = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$Start = Join-Path ([Environment]::GetFolderPath('Programs')) 'Verge.lnk'
$Desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'Verge.lnk'
if ($null -ne [Microsoft.Win32.Registry]::GetValue($Run, 'Verge', $null) -or
    $null -ne [Microsoft.Win32.Registry]::GetValue($Approved, 'Verge', $null) -or
    (Test-Path $Start) -or (Test-Path $Desktop)) { throw 'Runner already has Verge login settings or shortcuts' }

$Flags = '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
function Install-VergeTest {
    $Process = Start-Process -FilePath $Setup -ArgumentList "$Flags /TASKS=desktopicon" -PassThru -Wait
    if ($Process.ExitCode -ne 0) { throw "Setup failed ($($Process.ExitCode))" }
    Test-VergePayload $App
    $Shell = New-Object -ComObject WScript.Shell
    foreach ($Shortcut in @($Start, $Desktop)) {
        if (-not (Test-Path $Shortcut) -or $Shell.CreateShortcut($Shortcut).TargetPath -ne "$App\verge-gpui.exe") {
            throw "Invalid shortcut: $Shortcut"
        }
    }
    & "$App\verge-gpui.exe" cli --help
    if ($LASTEXITCODE -ne 0) { throw 'Installed CLI failed' }
}

function Uninstall-VergeTest {
    $Process = Start-Process -FilePath "$App\unins000.exe" -ArgumentList $Flags -PassThru -Wait
    if ($Process.ExitCode -ne 0 -or (Test-Path "$App\verge-gpui.exe")) { throw 'Uninstall failed' }
    if ((Test-Path $Start) -or (Test-Path $Desktop)) { throw 'Shortcut left behind' }
    if ((Get-Content -LiteralPath "$App\user-data.txt") -ne 'preserve') { throw 'User file removed' }
}

Install-VergeTest
Set-Content -LiteralPath "$App\user-data.txt" -Value 'preserve'
$Approval = [byte[]](2,0,0,0,0,0,0,0,0,0,0,0)
$Command = '"' + $App + '\verge-gpui.exe"'
[Microsoft.Win32.Registry]::SetValue($Run, 'Verge', $Command)
[Microsoft.Win32.Registry]::SetValue($Approved, 'Verge', $Approval)
Install-VergeTest
if ([Microsoft.Win32.Registry]::GetValue($Run, 'Verge', $null) -ne $Command) { throw 'Upgrade changed login command' }
Uninstall-VergeTest
if ($null -ne [Microsoft.Win32.Registry]::GetValue($Run, 'Verge', $null) -or
    $null -ne [Microsoft.Win32.Registry]::GetValue($Approved, 'Verge', $null)) {
    throw 'Uninstall left login settings for this installation'
}

Install-VergeTest
$Other = '"' + $Temp + '\' + $Name + '\verge-gpui.exe" --daemon'
[Microsoft.Win32.Registry]::SetValue($Run, 'Verge', $Other)
[Microsoft.Win32.Registry]::SetValue($Approved, 'Verge', $Approval)
Uninstall-VergeTest
if ([Microsoft.Win32.Registry]::GetValue($Run, 'Verge', $null) -ne $Other -or
    ([Microsoft.Win32.Registry]::GetValue($Approved, 'Verge', $null) -join ',') -ne ($Approval -join ',')) {
    throw 'Uninstall modified login settings belonging to a portable copy'
}
foreach ($Key in @($Run, $Approved)) {
    Remove-ItemProperty -LiteralPath "Registry::$Key" -Name Verge
}
