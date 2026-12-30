# Install the same verified compiler on both GitHub-hosted Windows architectures.
$ErrorActionPreference = 'Stop'
$Installer = Join-Path $env:RUNNER_TEMP 'innosetup-6.7.4.exe'
$Destination = Join-Path $env:RUNNER_TEMP 'InnoSetup'
Invoke-WebRequest -Uri 'https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe' -OutFile $Installer
if ((Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash -ne 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c') {
    throw 'Unexpected Inno Setup installer digest'
}
$Process = Start-Process -FilePath $Installer -ArgumentList "/CURRENTUSER /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /DIR=`"$Destination`"" -PassThru -Wait
if ($Process.ExitCode -ne 0 -or -not (Test-Path -LiteralPath "$Destination\ISCC.exe")) {
    throw "Inno Setup installation failed ($($Process.ExitCode))"
}
Add-Content -LiteralPath $env:GITHUB_PATH -Value $Destination
