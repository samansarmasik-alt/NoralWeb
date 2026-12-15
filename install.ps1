#Requires -Version 5.1
<#
.SYNOPSIS
  Installs the NoralWeb terminal client: `noral` works from anywhere.
.DESCRIPTION
  Downloads noral-cli from the GitHub release into LOCALAPPDATA\NoralWeb\bin
  as noral.exe and adds it to the user PATH. No more double-clicking an exe:
  type `noral "sorgu"` in a terminal (opencode-style).
  Turkish notes: kurulum dizini + PATH islemi otomatiktir.
.PARAMETER InstallDir
  Install directory (change for tests).
.PARAMETER NoPath
  Skip PATH change (tests / locked environments).
.EXAMPLE
  irm https://raw.githubusercontent.com/samansarmasik-alt/NoralWeb/main/install.ps1 | iex
#>
param(
  [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "NoralWeb\bin"),
  [switch]$NoPath
)
$ErrorActionPreference = "Stop"
# $Tag guncellendiginde $ExpectedSha256 de ayni commit'te guncellenmelidir.
$Tag = "v0.37.0"
$Asset = "noral-cli-v37.exe"
$ExpectedSha256 = "7c16ee84d6f3847fbc83dc39fb56f4461ea3f56e1e52125a309781dfd3a65d87"
$Url = "https://github.com/samansarmasik-alt/NoralWeb/releases/download/$Tag/$Asset"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("noral-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null
$TmpFile = Join-Path $TmpDir $Asset
$Dest = Join-Path $InstallDir "noral.exe"
try {
  Write-Output "indirilen: $Url"
  Invoke-WebRequest -Uri $Url -OutFile $TmpFile -UseBasicParsing
  $ActualSha256 = (Get-FileHash -Path $TmpFile -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($ActualSha256 -ne $ExpectedSha256.ToLowerInvariant()) {
    Remove-Item -LiteralPath $TmpFile -Force -ErrorAction SilentlyContinue
    throw "SHA-256 dogrulamasi basarisiz ($Asset). Beklenen: $ExpectedSha256, bulunan: $ActualSha256"
  }
  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
  Move-Item -LiteralPath $TmpFile -Destination $Dest -Force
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
