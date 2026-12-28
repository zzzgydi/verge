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
    'x86_64-pc-windows-msvc' { $StageName = 'Verge-windows-x86_64'; $Machine = 0x8664 }
    'aarch64-pc-windows-msvc' { $StageName = 'Verge-windows-arm64'; $Machine = 0xAA64 }
    default { throw "Unsupported Windows target: $Target" }
}
$StageDir = Join-Path $DistDir $StageName
$ArchiveName = "$StageName.zip"
$ArchivePath = Join-Path $DistDir $ArchiveName
$ChecksumPath = "$ArchivePath.sha256"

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
foreach ($OldFile in @($ArchivePath, $ChecksumPath)) {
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
$HelperHash = (Get-FileHash -LiteralPath $StagedHelper -Algorithm SHA256).Hash.ToLowerInvariant()
$HelperUtf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $HelperDir 'verge-helper.sha256'), "$HelperHash`n", $HelperUtf8)
Copy-Item -LiteralPath $MihomoBin -Destination (Join-Path $SidecarDir 'verge-mihomo.exe')
Copy-Item -LiteralPath (Join-Path $RepoDir 'assets\mihomo\manifest.json') -Destination (Join-Path $SidecarDir 'manifest.json')
if ($TapdBin) {
    if (-not (Test-Path -LiteralPath $TapdBin -PathType Leaf)) {
        throw "Resolved verge-tapd sidecar not found: $TapdBin"
    }
    $BinDir = Join-Path $StageDir 'bin'
    New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
    Copy-Item -LiteralPath $TapdBin -Destination (Join-Path $BinDir 'verge-tapd.exe')
}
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

Compress-Archive -Path $StageDir -DestinationPath $ArchivePath -Force
if (-not (Test-Path -LiteralPath $ArchivePath -PathType Leaf)) {
    throw "Release archive was not created: $ArchivePath"
}

$Hash = (Get-FileHash -LiteralPath $ArchivePath -Algorithm SHA256).Hash.ToLowerInvariant()
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($ChecksumPath, "$Hash  $ArchiveName`n", $Utf8NoBom)

Write-Output $ArchivePath
Write-Output $ChecksumPath
