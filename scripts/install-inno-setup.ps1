# Install the same verified compiler on both GitHub-hosted Windows architectures.
$ErrorActionPreference = 'Stop'
$Installer = Join-Path $env:RUNNER_TEMP 'innosetup-7.1.1-x64.exe'
$Destination = Join-Path $env:RUNNER_TEMP 'InnoSetup'
Invoke-WebRequest -Uri 'https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/innosetup-7.1.1-x64.exe' -OutFile $Installer
if ((Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash -ne '8a5a6711c3766a6e5fb74f280ba0e3551e719ce94538d901fdbd1f8f9920b3f0') {
    throw 'Unexpected Inno Setup installer digest'
}
$Process = Start-Process -FilePath $Installer -ArgumentList "/CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$Destination`"" -PassThru -Wait
if ($Process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath "$Destination\ISCC.exe")) {
    throw "Inno Setup installation failed ($($Process.ExitCode))"
}
Add-Content -LiteralPath $env:GITHUB_PATH -Value $Destination