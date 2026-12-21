# Spaces installer for Windows.
#
#   irm https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.ps1 | iex
#
# The in-app update runs it with SPACES_WAIT_PID and SPACES_RESTART: it downloads first,
# then closes the app, waits until it is gone, installs and opens it again (the old one if the
# update failed), and writes ~\.spaces\update-result.json for the app to show.
#
# Remove it (your spaces folder and ~\.spaces stay):
#   $env:SPACES_UNINSTALL = "1"; irm https://raw.githubusercontent.com/Lautaro005/Spaces/main/install.ps1 | iex
param([switch]$Uninstall)
$ErrorActionPreference = "Stop"
$Repo = if ($env:SPACES_REPO) { $env:SPACES_REPO } else { "Lautaro005/Spaces" }
$BinDir = Join-Path $HOME ".local\bin"
$Dirs = @("$env:LOCALAPPDATA\Spaces", "$env:LOCALAPPDATA\Programs\Spaces")
$ObHome = if ($env:SPACES_HOME) { $env:SPACES_HOME } else { Join-Path $HOME ".spaces" }
$WaitPid = $env:SPACES_WAIT_PID
$Restart = ($env:SPACES_RESTART -eq "1") -or [bool]$WaitPid

function Say($m) { Write-Host "▸ $m" -ForegroundColor DarkYellow }
function Ok($m) { Write-Host "✓ $m" -ForegroundColor DarkGreen }

if ($Uninstall -or $env:SPACES_UNINSTALL -eq "1") {
  try { Invoke-WebRequest -Uri "http://127.0.0.1:47990/api/quit" -Method Post -Headers @{ "X-Spaces" = "1" } -UseBasicParsing -TimeoutSec 3 | Out-Null } catch {}
  Get-Process spaces -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  $un = Get-ChildItem $Dirs -Filter "uninstall.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($un) { Start-Process $un.FullName -ArgumentList "/S" -Wait }
  Remove-Item (Join-Path $BinDir "spaces.cmd") -ErrorAction SilentlyContinue
  Ok "Removed Spaces. Your spaces were not touched; settings stay in $HOME\.spaces"
  return
}

Write-Host ""
Write-Host "  Spaces — your local AI mini apps" -ForegroundColor White
Write-Host ""
Say "Looking up the latest release"
$rel = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -Headers @{ "Accept" = "application/vnd.github+json"; "User-Agent" = "spaces-installer" }
$asset = $rel.assets | Where-Object { $_.name -match "x64-setup\.exe$" } | Select-Object -First 1
if (-not $asset) { throw "Release $($rel.tag_name) has no Windows installer yet." }

function Find-Exe { Get-ChildItem $Dirs -Filter "spaces.exe" -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1 }

function Write-Result($ok, $msg) {
  if (-not $Restart) { return }
  New-Item -ItemType Directory -Force -Path $ObHome | Out-Null
  @{ ok = $ok; version = "$($rel.tag_name)".TrimStart("v"); message = "$msg"; at = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() } |
    ConvertTo-Json -Compress | Set-Content -Path (Join-Path $ObHome "update-result.json") -Encoding UTF8
}

# Closes the running app and waits until it is really gone (a process that is still exiting keeps
# the single-instance lock, and the new one would just focus it and quit).
function Stop-App {
  # Ask Spaces to stop its spaces first, then make sure it is gone.
  $port = 47990
  $pf = Join-Path $ObHome "port"
  if (Test-Path $pf) { $port = [int](Get-Content $pf -Raw).Trim() }
  try { Invoke-WebRequest -Uri "http://127.0.0.1:$port/api/quit" -Method Post -Headers @{ "X-Spaces" = "1" } -UseBasicParsing -TimeoutSec 3 | Out-Null } catch {}
  if ($WaitPid) {
    $p = Get-Process -Id ([int]$WaitPid) -ErrorAction SilentlyContinue
    if ($p) { $p.CloseMainWindow() | Out-Null; $p.WaitForExit(5000) | Out-Null }
  }
  Get-Process spaces -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Wait-Process -Name spaces -Timeout 15 -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 500
}

$tmp = Join-Path $env:TEMP "spaces-setup.exe"
Say "Downloading Spaces $($rel.tag_name)"
Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $tmp -UseBasicParsing
# Check it against the release's SHA256SUMS.txt before running it. A mismatch, or no entry, stops
# here with the app still open.
$sums = $rel.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1
if ($sums) {
  $list = (Invoke-WebRequest -Uri $sums.browser_download_url -UseBasicParsing).Content
  if ($list -is [byte[]]) { $list = [Text.Encoding]::UTF8.GetString($list) }
  $want = $null
  foreach ($line in ($list -split "`n")) {
    $parts = $line.Trim() -split "\s+", 2
    if ($parts.Count -eq 2 -and $parts[1].TrimStart("*") -eq $asset.name) { $want = $parts[0].ToLower(); break }
  }
  if (-not $want) { Remove-Item $tmp -ErrorAction SilentlyContinue; throw "SHA256SUMS.txt has no entry for $($asset.name)." }
  $got = (Get-FileHash -Algorithm SHA256 -Path $tmp).Hash.ToLower()
  if ($got -ne $want) {
    Remove-Item $tmp -ErrorAction SilentlyContinue
    Write-Result $false "the download did not match its SHA256"
    throw "The download does not match its SHA256 ($($asset.name)): not installing it."
  }
  Ok "Checksum verified"
} else {
  Remove-Item $tmp -ErrorAction SilentlyContinue
  throw "Release $($rel.tag_name) has no SHA256SUMS.txt: not installing it."
}
Stop-App
try {
  $p = Start-Process $tmp -ArgumentList "/S" -Wait -PassThru
  if ($p.ExitCode -ne 0) { throw "the installer exited with code $($p.ExitCode)" }
} catch {
  Write-Result $false "$_"
  # The app was closed for the update: open the old one again so it never just disappears.
  $old = Find-Exe
  if ($Restart -and $old) { Start-Process $old.FullName }
  throw
} finally {
  Remove-Item $tmp -ErrorAction SilentlyContinue
}

$exe = Find-Exe
New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
$shim = Join-Path $BinDir "spaces.cmd"
if ($exe) {
  Set-Content -Path $shim -Encoding ASCII -Value @"
@echo off
if "%~1"=="" (start "" "$($exe.FullName)" & exit /b)
if "%~1"=="start" (start "" "$($exe.FullName)" & exit /b)
"$($exe.FullName)" %*
"@
}
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$BinDir*") {
  [Environment]::SetEnvironmentVariable("Path", "$BinDir;$userPath", "User")
  Say "Added $BinDir to your PATH (open a new terminal to use 'spaces')"
}
Ok "Installed Spaces $($rel.tag_name). Find it in the Start menu or run: spaces"
Write-Result $true "installed $($rel.tag_name)"
if ($exe -and -not $env:SPACES_NO_OPEN) { Start-Process $exe.FullName }
