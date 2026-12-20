param(
    [string]$Notes = "",
    [string]$Repo = "awei0604/PDF_Toolbox"
)

$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $PSScriptRoot
$KeyPath = Join-Path $RootDir ".tauri-keys\pdftoolbox.key"
$TauriConfPath = Join-Path $RootDir "src-tauri\tauri.conf.json"

if (-not (Test-Path $KeyPath)) {
    Write-Error "Signing private key not found at: $KeyPath"
    exit 1
}

$TauriConf = Get-Content $TauriConfPath -Raw -Encoding UTF8 | ConvertFrom-Json
$Version = $TauriConf.version
if ([string]::IsNullOrWhiteSpace($Version)) {
    Write-Error "Could not read version from $TauriConfPath"
    exit 1
}

Write-Host "Building signed release for PDF Toolbox v$Version ..." -ForegroundColor Cyan

# Set private key for Tauri updater artifact signing
$env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content $KeyPath -Raw).Trim()
if (-not $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
}

Push-Location $RootDir
try {
    npm.cmd run tauri build
    if ($LASTEXITCODE -ne 0) {
        Write-Error "tauri build failed with exit code $LASTEXITCODE"
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}

$NsisDir = Join-Path $RootDir "src-tauri\target\release\bundle\nsis"
$ExeFile = Get-ChildItem -Path $NsisDir -Filter "*_${Version}_x64-setup.exe" | Select-Object -First 1
if (-not $ExeFile) {
    Write-Error "Installer .exe for version $Version not found in $NsisDir"
    exit 1
}

$SigFilePath = "$($ExeFile.FullName).sig"
if (-not (Test-Path $SigFilePath)) {
    Write-Error "Signature file not found: $SigFilePath"
    exit 1
}

$Signature = (Get-Content $SigFilePath -Raw).Trim()

# Use a space-free filename so GitHub Releases asset URL matches 100%
$CleanExeName = "PDF-Toolbox_${Version}_x64-setup.exe"
$OutputDir = Join-Path $RootDir "release-output\v$Version"
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

$DestExePath = Join-Path $OutputDir $CleanExeName
Copy-Item -Path $ExeFile.FullName -Destination $DestExePath -Force

$PubDate = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
$DownloadUrl = "https://github.com/$Repo/releases/download/v$Version/$CleanExeName"

$LatestObj = [ordered]@{
    version   = $Version
    notes     = $Notes
    pub_date  = $PubDate
    platforms = [ordered]@{
        "windows-x86_64" = [ordered]@{
            signature = $Signature
            url       = $DownloadUrl
        }
    }
}

$LatestJson = $LatestObj | ConvertTo-Json -Depth 5
$LatestJsonPath = Join-Path $OutputDir "latest.json"
[System.IO.File]::WriteAllText($LatestJsonPath, $LatestJson, [System.Text.UTF8Encoding]::new($false))

Write-Host ""
Write-Host "Release artifacts ready in: $OutputDir" -ForegroundColor Green
Write-Host "Upload BOTH files to GitHub Release tag 'v$Version':" -ForegroundColor Yellow
Write-Host "  1. $DestExePath"
Write-Host "  2. $LatestJsonPath"
