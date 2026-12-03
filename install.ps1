<#
.SYNOPSIS
Install the native anyfeedback binary for Windows into ~/.anyfeedback/bin.

.DESCRIPTION
Downloads anyfeedback-x86_64-pc-windows-msvc.exe and SHA256SUMS from the release (the latest one, or -Version vX.Y.Z),
checks the binary against its SHA256 line and only then moves it to ~/.anyfeedback/bin/anyfeedback.exe. A missing line or a
different hash stops the install and leaves any installed binary untouched. -Base replaces the download location, for a
mirror or a local folder of release files.
#>
param(
    [string]$Version = "latest",
    [string]$Base = ""
)
$ErrorActionPreference = "Stop"
$asset = "anyfeedback-x86_64-pc-windows-msvc.exe"
if (-not $Base) {
    $repo = "https://github.com/mindtec-victorf/anyfeedback/releases"
    $Base = if ($Version -eq "latest") { "$repo/latest/download" } else { "$repo/download/$Version" }
}
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("anyfeedback-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $bin = Join-Path $tmp $asset
    $sums = Join-Path $tmp "SHA256SUMS"
    Invoke-WebRequest -UseBasicParsing -Uri "$Base/$asset" -OutFile $bin
    Invoke-WebRequest -UseBasicParsing -Uri "$Base/SHA256SUMS" -OutFile $sums
    $line = Get-Content $sums | Where-Object { ($_ -split '\s+\*?')[1] -eq $asset } | Select-Object -First 1
    if (-not $line) { throw "SHA256SUMS has no line for $asset" }
    $want = ($line -split '\s+')[0].ToLower()
    $got = (Get-FileHash -Algorithm SHA256 $bin).Hash.ToLower()
    if ($got -ne $want) { throw "SHA256 mismatch for ${asset}: expected $want, got $got" }
    $dest = Join-Path $HOME ".anyfeedback\bin"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Move-Item -Force $bin (Join-Path $dest "anyfeedback.exe")
    Write-Output "anyfeedback installed: $(Join-Path $dest 'anyfeedback.exe') (sha256 $got)"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
