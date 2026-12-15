#Requires -Version 5.1
<#
.SYNOPSIS
  Installs the NoralWeb terminal client: `noral` works from anywhere.
.DESCRIPTION
  Downloads noral-cli from the GitHub release into LOCALAPPDATA\NoralWeb\bin
  as noral.exe, verifies its SHA-256 checksum, and adds it to the user PATH.
  Turkish notes: kurulum dizini + SHA-256 dogrulama + PATH islemi otomatiktir.
.PARAMETER InstallDir
  Install directory (change for tests).
.PARAMETER NoPath
  Skip PATH change (tests / locked environments).
.PARAMETER Version
  Release version to install (default: 0.37.0).
.PARAMETER ExpectedSha256
  Optional expected SHA-256 hex digest (overrides remote SHA256SUMS lookup).
.EXAMPLE
  irm https://raw.githubusercontent.com/samansarmasik-alt/NoralWeb/main/install.ps1 | iex
#>
param(
  [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "NoralWeb\bin"),
  [switch]$NoPath,
  [string]$Version = "0.37.0",
  [string]$ExpectedSha256 = ""
)
$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Tag = "v$($Version.TrimStart('v'))"
$Asset = "noral-cli-windows-x64.exe"
$BaseUrl = "https://github.com/samansarmasik-alt/NoralWeb/releases/download/$Tag"
$Url = "$BaseUrl/$Asset"

$Dest = Join-Path $InstallDir "noral.exe"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("noral-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null
$TmpDest = Join-Path $TmpDir $Asset

try {
  Write-Output "indirilen: $Url"
  Invoke-WebRequest -Uri $Url -OutFile $TmpDest -UseBasicParsing

  $Expected = $ExpectedSha256.Trim().ToLowerInvariant()
  if (-not $Expected) {
    try {
      $SumsText = (Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS" -UseBasicParsing).Content
      foreach ($line in ($SumsText -split "`r?`n")) {
        if ($line -match '^\s*([0-9a-fA-F]{64})\s+\*?(.+?)\s*$') {
          if ($Matches[2].Trim() -eq $Asset) {
            $Expected = $Matches[1].ToLowerInvariant()
            break
          }
        }
      }
    } catch {
      $Expected = ""
    }
    if (-not $Expected) {
      $SingleSum = (Invoke-WebRequest -Uri "$Url.sha256" -UseBasicParsing).Content
      if ($SingleSum -match '([0-9a-fA-F]{64})') {
        $Expected = $Matches[1].ToLowerInvariant()
      }
    }
  }

  if (-not $Expected) {
    throw "HATA: $Asset icin SHA-256 dogrulama ozeti bulunamadi."
  }

  $Actual = (Get-FileHash -Path $TmpDest -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Actual -ne $Expected) {
    throw "HATA: SHA-256 uyusmazligi! beklenen=$Expected bulunan=$Actual"
  }

  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
  Move-Item -LiteralPath $TmpDest -Destination $Dest -Force
} finally {
  if (Test-Path -LiteralPath $TmpDir) {
    Remove-Item -LiteralPath $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
Write-Output "kuruldu: $Dest"
& $Dest --version
if (-not $NoPath) {
  $cur = [Environment]::GetEnvironmentVariable("Path", "User")
  if ($cur -split ";" -notcontains $InstallDir) {
    [Environment]::SetEnvironmentVariable("Path", "$cur;$InstallDir", "User")
    Write-Output "PATH eklendi (yeni terminalde gecerli): $InstallDir"
  } else {
    Write-Output "PATH icinde zaten var."
  }
}
Write-Output 'kullanim: noral "sorgu"  |  noral --agent "soru"  |  noral --testmode'
