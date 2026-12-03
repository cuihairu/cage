# Cage one-shot install (Windows): downloads the binary over an anonymous
# direct link from the rolling nightly Release (no Actions artifacts, no
# token of any kind), verifies SHA256 and installs it into
# %LOCALAPPDATA%\cage, appending that directory to the user-level PATH.
# Linux / macOS use install.sh.
#
# Usage (PowerShell):
#   irm https://raw.githubusercontent.com/cuihairu/cage/main/scripts/install.ps1 | iex
#   .\install.ps1                 # install the latest nightly (adds the install dir to the user PATH by default)
#   .\install.ps1 -NoPath         # do not touch PATH, only print how to add it manually
#   .\install.ps1 -Version v0.1.0 # install a given Release tag (that tag's Release must carry the platform asset)
#   .\install.ps1 -Uninstall      # uninstall
#
# Requires: PowerShell 5.1+ (ships with Windows); no admin rights needed.

param(
  [string]$Version = "nightly",
  [switch]$NoPath,
  [switch]$Uninstall
)

$ErrorActionPreference = "Stop"
# Older PowerShell (5.1) may not have TLS 1.2 enabled by default
try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch {}

$Repo = if ($env:CAGE_REPO) { $env:CAGE_REPO } else { "cuihairu/cage" }
$ExeName = "cage.exe"
$InstallDir = Join-Path $env:LOCALAPPDATA "cage"
$ExePath = Join-Path $InstallDir $ExeName

if ($Uninstall) {
  if (Test-Path $ExePath) {
    Remove-Item $ExePath -Force
    Write-Host "removed $ExePath"
  } else {
    Write-Error "install.ps1: $ExePath not found (nothing to uninstall)"
    exit 1
  }
  Write-Host "若安装目录已不在使用，可从用户级 PATH 移除 $InstallDir。"
  exit 0
}

# Platform and assets: only the x86_64 trial leg (no assets for ARM64 yet)
if ($env:PROCESSOR_ARCHITECTURE -notmatch "AMD64") {
  Write-Error "install.ps1: 仅提供 Windows x86_64 资产（当前架构：$env:PROCESSOR_ARCHITECTURE）"
  exit 1
}
$Asset = "cage-$Version-windows-x86_64.zip"
$BaseUrl = "https://github.com/$Repo/releases/download/$Version"
$Tmp = Join-Path $env:TEMP ("cage-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null

function Fetch([string]$Url, [string]$OutFile) {
  # Anonymous direct link: no token, no Actions artifacts
  Invoke-WebRequest -Uri $Url -OutFile $OutFile -UseBasicParsing
}

try {
  Write-Host "下载 $Asset ..."
  Fetch "$BaseUrl/$Asset" (Join-Path $Tmp $Asset)
  Fetch "$BaseUrl/SHA256SUMS" (Join-Path $Tmp "SHA256SUMS")

  # SHA256SUMS line format (sha256sum --tag): SHA256 (asset) = <hex>
  $SumsPath = Join-Path $Tmp "SHA256SUMS"
  $Expected = $null
  foreach ($line in Get-Content $SumsPath) {
    if ($line -match "^SHA256 \($Asset\) = ([0-9a-fA-F]{64})$") {
      $Expected = $Matches[1].ToLowerInvariant()
      break
    }
  }
  if (-not $Expected) {
    Write-Error "install.ps1: SHA256SUMS 中找不到 $Asset（该 Release 缺此平台资产或校验单不完整）"
    exit 1
  }
  $Actual = (Get-FileHash (Join-Path $Tmp $Asset) -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Actual -ne $Expected) {
    Write-Error "install.ps1: SHA256 校验失败`n  期望: $Expected`n  实际: $Actual"
    exit 1
  }
  Write-Host "SHA256 校验通过"

  Expand-Archive -Path (Join-Path $Tmp $Asset) -DestinationPath $Tmp -Force
  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
  Move-Item (Join-Path $Tmp $ExeName) $ExePath -Force

  # User-level PATH (no admin rights): written by default, disabled by
  # -NoPath; if already present it is not appended again.
  if ($NoPath) {
    Write-Host ""
    Write-Host "注意：未把 $InstallDir 加入用户级 PATH（-NoPath）。手动加入："
    Write-Host '  [Environment]::SetEnvironmentVariable("Path", "' + $InstallDir + ';" + [Environment]::GetEnvironmentVariable("Path", "User"), "User")'
  } else {
    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (($UserPath -split ";") -notcontains $InstallDir) {
      try {
        $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        Write-Host "已把 $InstallDir 加入用户级 PATH（重开终端生效）"
      } catch {
        Write-Host "install.ps1: 警告：写入用户级 PATH 失败：$($_.Exception.Message)"
        Write-Host "  请手动把 $InstallDir 加入用户级 PATH（重开终端生效）"
      }
    } else {
      Write-Host "$InstallDir 已在用户级 PATH 中（跳过，重开终端生效）"
    }
  }

  Write-Host ""
  Write-Host "安装完成：$ExePath"
  & $ExePath --version
} finally {
  Remove-Item $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}
