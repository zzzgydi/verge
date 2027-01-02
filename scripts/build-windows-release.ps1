#Requires -Version 5.1
param([string]$Target = $env:CARGO_BUILD_TARGET)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoDir = (Resolve-Path (Join-Path $ScriptDir '..')).Path
$DistDir = if ($env:VERGE_DIST_DIR) { $env:VERGE_DIST_DIR } else { Join-Path $RepoDir 'dist' }
if (-not $Target) {
    $Target = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
}
switch ($Target) {
    'x86_64-pc-windows-msvc' { $StageName = 'Verge-windows-x86_64'; $Machine = 0x8664; $SetupArch = 'x64compatible' }
    'aarch64-pc-windows-msvc' { $StageName = 'Verge-windows-arm64'; $Machine = 0xAA64; $SetupArch = 'arm64' }
    default { throw "Unsupported Windows target: $Target" }
}
$StageDir = Join-Path $DistDir $StageName
$ArchiveName = "$StageName.zip"
$ArchivePath = Join-Path $DistDir $ArchiveName
$SetupPath = Join-Path $DistDir "$StageName-setup.exe"
$Version = (Select-String -Path "$RepoDir\apps\verge\Cargo.toml" -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
function Assert-VergeVersion([string]$Path, [string]$Description) {
    $Info = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($Path)
    # Inno Setup pads its fixed-width string resources with trailing spaces.
    if ($Info.ProductName.TrimEnd(' ') -cne 'Verge' -or $Info.ProductVersion.TrimEnd(' ') -cne $Version -or
        $Info.CompanyName.TrimEnd(' ') -cne 'Verge contributors' -or $Info.FileDescription.TrimEnd(' ') -cne $Description -or
        $Info.OriginalFilename.TrimEnd(' ') -cne (Split-Path $Path -Leaf) -or
        $Info.FileVersion.TrimEnd(' ') -cne $NumericVersion -or
        "$($Info.FileMajorPart).$($Info.FileMinorPart).$($Info.FileBuildPart).$($Info.FilePrivatePart)" -cne $NumericVersion -or
        "$($Info.ProductMajorPart).$($Info.ProductMinorPart).$($Info.ProductBuildPart).$($Info.ProductPrivatePart)" -cne $NumericVersion) {
        throw "Unexpected Windows version resource in $Path ($($Info.ProductName) $($Info.ProductVersion), file $($Info.FileVersion))"
    }
}

$Compiler = Get-Command ISCC.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $Compiler) {
    throw 'Inno Setup 7.1.1+ is required. Add its ISCC.exe directory to PATH.'
}

$PythonCmd = if (Get-Command python -ErrorAction SilentlyContinue) {
    'python'
} elseif (Get-Command python3 -ErrorAction SilentlyContinue) {
    'python3'
} else {
    throw 'Python 3 is required to fetch and verify the pinned Mihomo sidecar.'
}

$MihomoBin = (& $PythonCmd (Join-Path $RepoDir 'scripts\mihomo-release.py') fetch --platform $Target | Select-Object -Last 1).Trim()
if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $MihomoBin -PathType Leaf)) {
    throw "Failed to fetch verified Mihomo sidecar for $Target."
}

$TapdOutput = @(& $PythonCmd (Join-Path $RepoDir 'scripts\tap-release.py') fetch --platform $Target)
if ($LASTEXITCODE -ne 0) {
    throw "Failed to resolve verge-tapd sidecar for $Target."
}
$TapdBin = if ($TapdOutput.Count -gt 0) { ($TapdOutput | Select-Object -Last 1).Trim() } else { '' }

$env:VERGE_BUILD_CHANNEL = 'stable'
& cargo build `
    --manifest-path (Join-Path $RepoDir 'Cargo.toml') `
    --target $Target `
    --release `
    --locked `
    -p verge `
    --bin verge-gpui `
    -p verge-helper `
    --bin verge-helper
if ($LASTEXITCODE -ne 0) {
    throw "cargo build failed with exit code $LASTEXITCODE"
}

$MetadataJson = & cargo metadata --manifest-path (Join-Path $RepoDir 'Cargo.toml') --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) {
    throw "cargo metadata failed with exit code $LASTEXITCODE"
}
$TargetDir = ($MetadataJson | ConvertFrom-Json).target_directory
$BinaryPath = Join-Path $TargetDir "$Target\release\verge-gpui.exe"
if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
    throw "Built binary not found: $BinaryPath"
}
$HelperBinaryPath = Join-Path $TargetDir "$Target\release\verge-helper.exe"
if (-not (Test-Path -LiteralPath $HelperBinaryPath -PathType Leaf)) {
    throw "Built helper binary not found: $HelperBinaryPath"
}

New-Item -ItemType Directory -Path $DistDir -Force | Out-Null
if (Test-Path -LiteralPath $StageDir) {
    Remove-Item -LiteralPath $StageDir -Recurse -Force
}
foreach ($OldFile in @($ArchivePath, "$ArchivePath.sha256", $SetupPath, "$SetupPath.sha256")) {
    if (Test-Path -LiteralPath $OldFile) {
        Remove-Item -LiteralPath $OldFile -Force
    }
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null
$SidecarDir = Join-Path $StageDir 'sidecar'
New-Item -ItemType Directory -Path $SidecarDir -Force | Out-Null

Copy-Item -LiteralPath $BinaryPath -Destination (Join-Path $StageDir 'verge-gpui.exe')
$HelperDir = Join-Path $StageDir 'helper'
New-Item -ItemType Directory -Path $HelperDir -Force | Out-Null
$StagedHelper = Join-Path $HelperDir 'verge-helper.exe'
Copy-Item -LiteralPath $HelperBinaryPath -Destination $StagedHelper
Copy-Item -LiteralPath $MihomoBin -Destination (Join-Path $SidecarDir 'verge-mihomo.exe')
Copy-Item -LiteralPath (Join-Path $RepoDir 'assets\mihomo\manifest.json') -Destination (Join-Path $SidecarDir 'manifest.json')
if (-not $TapdBin -or -not (Test-Path -LiteralPath $TapdBin -PathType Leaf)) {
    throw "Resolved verge-tapd sidecar not found: $TapdBin"
}
$BinDir = Join-Path $StageDir 'bin'
New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
Copy-Item -LiteralPath $TapdBin -Destination (Join-Path $BinDir 'verge-tapd.exe')
Copy-Item -LiteralPath (Join-Path $RepoDir 'LICENSE') -Destination (Join-Path $StageDir 'LICENSE')
Copy-Item -LiteralPath (Join-Path $RepoDir 'THIRD_PARTY_NOTICES.md') -Destination (Join-Path $StageDir 'THIRD_PARTY_NOTICES.md')
Copy-Item -LiteralPath (Join-Path $RepoDir 'README.md') -Destination (Join-Path $StageDir 'README.md')

# Windows on ARM can run x64 executables, so a launch test alone cannot detect a mixed bundle.
foreach ($Exe in Get-ChildItem -LiteralPath $StageDir -Recurse -File -Filter '*.exe') {
    $Reader = [System.IO.BinaryReader]::new($Exe.OpenRead())
    try {
        $Reader.BaseStream.Position = 0x3c
        $Reader.BaseStream.Position = $Reader.ReadUInt32()
        if ($Reader.ReadUInt32() -ne 0x4550 -or $Reader.ReadUInt16() -ne $Machine) {
            throw "Expected a $Target executable in $($Exe.Name)."
        }
    } finally {
        $Reader.Dispose()
    }
}

$StagedApp = Join-Path $StageDir 'verge-gpui.exe'
$NumericVersion = [System.Diagnostics.FileVersionInfo]::GetVersionInfo($StagedApp).FileVersion
if ($NumericVersion -notmatch '^\d+\.\d+\.\d+\.\d+$') { throw 'Expected a four-part Windows version' }
Assert-VergeVersion $StagedApp 'Verge Desktop Client'
Assert-VergeVersion $StagedHelper 'Verge Privileged Helper'
& $PythonCmd (Join-Path $RepoDir 'scripts\verify-payload.py') $StageDir $Target
if ($LASTEXITCODE -ne 0) { throw "Invalid Windows payload for $Target" }
Compress-Archive -Path $StageDir -DestinationPath $ArchivePath -Force

& $Compiler.Source '/Qp' "/DVergeVersion=$Version" "/DVergeNumericVersion=$NumericVersion" "/DVergeArch=$SetupArch" `
    "/DVergeStage=$StageDir" "/DVergeDist=$DistDir" "/DVergeName=$StageName" `
    (Join-Path $RepoDir 'packaging\windows\verge.iss')
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compilation failed with exit code $LASTEXITCODE"
}

Assert-VergeVersion $SetupPath 'Verge Setup'
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
foreach ($Asset in @($ArchivePath, $SetupPath)) {
    if ((Get-Item -LiteralPath $Asset).Length -eq 0) {
        throw "Empty release asset: $Asset"
    }
    $Hash = (Get-FileHash -LiteralPath $Asset -Algorithm SHA256).Hash.ToLowerInvariant()
    $Name = Split-Path -Leaf $Asset
    [System.IO.File]::WriteAllText("$Asset.sha256", "$Hash  $Name`n", $Utf8NoBom)
    Write-Output $Asset
    Write-Output "$Asset.sha256"
}
