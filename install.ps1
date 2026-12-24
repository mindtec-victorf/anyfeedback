<#
.SYNOPSIS
Install the native anyfeedback binary for Windows into ~/.anyfeedback/bin, and the AnyFeedback desktop app.

.DESCRIPTION
Downloads SHA256SUMS and anyfeedback-x86_64-pc-windows-msvc.exe from the release (the latest one, or -Version vX.Y.Z) and
checks the binary against its SHA256 line. Then downloads the desktop app installer
AnyFeedback-x86_64-pc-windows-msvc-setup.exe and checks it the same way. A missing line or a different hash stops the install
before anything is replaced. Only then the binary moves to ~/.anyfeedback/bin/anyfeedback.exe (a binary already there is
renamed to anyfeedback.exe.old-<ticks>, so a running copy does not block the install, and such copies left by earlier
installs are deleted when no longer running), the app installer runs
silently for the current user, and the app starts in the tray, so `anyfeedback open-canvas` opens canvases in it. Files
downloaded this way carry no mark of the web, so Windows shows no SmartScreen prompt for the unsigned installer. -NoApp
installs only the binary. -Base replaces the download location, for a mirror or a local folder of release files.
#>
param(
    [string]$Version = "latest",
    [string]$Base = "",
    [switch]$NoApp
)
$ErrorActionPreference = "Stop"
$asset = "anyfeedback-x86_64-pc-windows-msvc.exe"
$setup = "AnyFeedback-x86_64-pc-windows-msvc-setup.exe"
if (-not $Base) {
    $repo = "https://github.com/mindtec-victorf/anyfeedback/releases"
    $Base = if ($Version -eq "latest") { "$repo/latest/download" } else { "$repo/download/$Version" }
}
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("anyfeedback-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $sums = Join-Path $tmp "SHA256SUMS"
    Invoke-WebRequest -UseBasicParsing -Uri "$Base/SHA256SUMS" -OutFile $sums
    $fetch = {
        param($name)
        $file = Join-Path $tmp $name
        Invoke-WebRequest -UseBasicParsing -Uri "$Base/$name" -OutFile $file
        $line = Get-Content $sums | Where-Object { ($_ -split '\s+\*?')[1] -eq $name } | Select-Object -First 1
        if (-not $line) { throw "SHA256SUMS has no line for $name" }
        $want = ($line -split '\s+')[0].ToLower()
        $got = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLower()
        if ($got -ne $want) { throw "SHA256 mismatch for ${name}: expected $want, got $got" }
        $file
    }
    $bin = & $fetch $asset
    $installer = if ($NoApp) { $null } else { & $fetch $setup }
    $dest = Join-Path $HOME ".anyfeedback\bin"
    New-Item -ItemType Directory -Force -Path $dest | Out-Null
    Get-ChildItem $dest -Filter "anyfeedback.exe.old-*" | Remove-Item -Force -ErrorAction SilentlyContinue
    $target = Join-Path $dest "anyfeedback.exe"
    $marker = Join-Path $HOME ".anyfeedback\installing"
    Set-Content -Path $marker -Value ""
    if (Test-Path $target) { try { & $target stop 2>&1 | Out-Null } catch { } }
    $b = $target
    if ((Test-Path $b) -and [version](((& $b --version) -split ' ')[-1]) -lt [version]'2.9.3') { Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -eq $b -and $_.CommandLine -match 'anyfeedback(\.exe)?\W*\s+watch(\s|$)' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force } }
    if (Test-Path $target) { Rename-Item $target ("anyfeedback.exe.old-" + [DateTime]::UtcNow.Ticks) }
    Move-Item -Force $bin $target
    Write-Output "anyfeedback installed: $(Join-Path $dest 'anyfeedback.exe')"
    if ($installer) {
        Get-Process anyfeedback-app -ErrorAction SilentlyContinue | Stop-Process -Force
        $p = Start-Process -FilePath $installer -ArgumentList "/S" -Wait -PassThru
        if ($p.ExitCode -ne 0) { throw "the app installer failed with exit code $($p.ExitCode)" }
        $key = Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall -ErrorAction SilentlyContinue |
            Get-ItemProperty | Where-Object { $_.DisplayName -eq "AnyFeedback" } | Select-Object -First 1
        if (-not $key) { throw "the app installer finished but AnyFeedback is not installed" }
        $app = Join-Path $key.InstallLocation.Trim('"') "anyfeedback-app.exe"
        Start-Process -FilePath $app -ArgumentList "--hidden"
        Write-Output "AnyFeedback app installed: $app (running in the tray)"
    }
} finally {
    Remove-Item -Force (Join-Path $HOME ".anyfeedback\installing") -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
