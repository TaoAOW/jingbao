<#
  Jingbao packager -- turn this Rust + Bevy + embedded-CPython project into a
  self-contained Windows application folder (and optionally a zip).

  Usage:
    powershell -NoProfile -ExecutionPolicy Bypass -File pack.ps1
    powershell -NoProfile -ExecutionPolicy Bypass -File pack.ps1 -Profile debug -NoBuild
    powershell -NoProfile -ExecutionPolicy Bypass -File pack.ps1 -NoZip -FullStdlib

  Output (default):
    <repo>\dist\Jingbao\             portable application folder
    <repo>\dist\Jingbao-win64.zip    the same folder, zipped (unless -NoZip)

  Why a custom script instead of PyInstaller/Nuitka:
    this is a *Rust* program that embeds CPython, not a Python program, so the
    usual Python packagers do not apply.

  Three things make the bundle self-contained:
    1. python314.dll is linked dynamically and must sit next to the exe
       (build.rs already copies it into target\<profile>\).
    2. CPython needs a "home": a folder containing Lib\ and DLLs\.  We ship a
       trimmed copy of the build-time interpreter as runtime\ and the launcher
       points PYTHONHOME at it -- no system Python required on the target PC.
    3. src/script/mod.rs only sets PYTHONHOME when it is not already set, so the
       launcher's value wins over the path baked in at compile time.
#>
[CmdletBinding()]
param(
  [ValidateSet('release', 'debug')][string]$Profile = 'release',
  [string]$OutDir = '',
  [string]$TargetDir = '',
  [switch]$NoBuild,
  [switch]$NoZip,
  [switch]$FullStdlib
)

$ErrorActionPreference = 'Stop'

function Info([string]$m) { Write-Host "[pack] $m" }
function Die([string]$m) { Write-Host "[pack][ERROR] $m" -ForegroundColor Red; exit 1 }

$repo = $PSScriptRoot
if (-not $repo) { $repo = Split-Path -Parent $MyInvocation.MyCommand.Definition }
if (-not (Test-Path (Join-Path $repo 'Cargo.toml'))) { Die "Cargo.toml not found next to this script ($repo)" }
Info "project: $repo"

# --- 1. find the build-time interpreter (defines what we ship) --------------
$pythonExe = $env:PYO3_PYTHON
if (-not $pythonExe) {
  $cfg = Join-Path $repo '.cargo\config.toml'
  if (Test-Path $cfg) {
    $hit = Select-String -Path $cfg -Pattern '^\s*PYO3_PYTHON\s*=\s*"([^"]+)"' -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($hit) { $pythonExe = $hit.Matches[0].Groups[1].Value }
  }
}
# TOML basic strings escape backslashes: "C:\\Users\\..." -> C:\Users\...
if ($pythonExe) { $pythonExe = $pythonExe.Replace('\\', '\') }
if (-not $pythonExe) { Die "PYO3_PYTHON is not set and was not found in .cargo\config.toml" }
$pyHome = Split-Path -Parent $pythonExe
if (-not (Test-Path (Join-Path $pyHome 'Lib\encodings'))) { Die "not a usable CPython home: $pyHome" }
Info "CPython home: $pyHome"

# --- 2. build ---------------------------------------------------------------
if (-not $NoBuild) {
  if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { Die "cargo not found in PATH" }
  $cargoArgs = @('build')
  if ($Profile -eq 'release') { $cargoArgs += '--release' }
  Info ("running: cargo " + ($cargoArgs -join ' '))
  Push-Location $repo
  try { & cargo @cargoArgs } finally { Pop-Location }
  if ($LASTEXITCODE -ne 0) { Die "cargo build failed (exit $LASTEXITCODE)" }
}

# --- 3. locate build output -------------------------------------------------
if (-not $TargetDir) {
  if ($env:CARGO_TARGET_DIR) { $TargetDir = $env:CARGO_TARGET_DIR } else { $TargetDir = Join-Path $repo 'target' }
}
$profileDir = Join-Path $TargetDir $Profile
$exePath = Join-Path $profileDir 'jingbao.exe'
if (-not (Test-Path $exePath)) { Die "missing $exePath -- build it first (omit -NoBuild)" }
Info ("binary: {0} ({1:N1} MB)" -f $exePath, ((Get-Item $exePath).Length / 1MB))

# --- 4. fresh output folder -------------------------------------------------
if (-not $OutDir) { $OutDir = Join-Path $repo 'dist' }
$OutDir = [IO.Path]::GetFullPath($OutDir)
$dest = [IO.Path]::GetFullPath((Join-Path $OutDir 'Jingbao'))
if ($dest -ne (Join-Path $OutDir 'Jingbao')) { Die "refusing to touch unexpected path: $dest" }
if (Test-Path $dest) {
  Info "clearing $dest"
  Remove-Item -LiteralPath $dest -Recurse -Force
}
New-Item -ItemType Directory -Path $dest -Force | Out-Null

function Copy-Tree([string]$Src, [string]$Dst, [string[]]$ExcludeDirs, [string[]]$ExcludeFiles) {
  if (-not (Test-Path $Src)) { Info "skip (missing): $Src"; return }
  $rcArgs = @($Src, $Dst, '/E', '/NJH', '/NJS', '/NFL', '/NDL', '/NP', '/R:1', '/W:1')
  foreach ($d in $ExcludeDirs) { $rcArgs += @('/XD', $d) }
  foreach ($f in $ExcludeFiles) { $rcArgs += @('/XF', $f) }
  & robocopy @rcArgs | Out-Null
  if ($LASTEXITCODE -ge 8) { Die "robocopy failed ($LASTEXITCODE): $Src -> $Dst" }
}

# --- 5. executable + its runtime DLLs --------------------------------------
Copy-Item -LiteralPath $exePath -Destination $dest -Force
Get-ChildItem $profileDir -File -Filter '*.dll' -ErrorAction SilentlyContinue |
  Where-Object { $_.Name -match '^(python3|vcruntime)' } |
  ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $dest -Force }

# --- 6. private CPython runtime --------------------------------------------
$rt = Join-Path $dest 'runtime'
$skipDirs = @()
if (-not $FullStdlib) {
  # site-packages on this machine is ~4.5 GB; the stdlib itself is ~17 MB.
  $skipDirs = @('site-packages', 'test', 'tests', 'tkinter', 'idlelib', 'lib2to3',
                'ensurepip', 'venv', 'turtledemo', 'pydoc_data', 'distutils', '__pycache__')
}
Copy-Tree (Join-Path $pyHome 'Lib')  (Join-Path $rt 'Lib')  $skipDirs @('*.pyc')
# keep libcrypto/libssl: `import random` -> hashlib -> _hashlib needs them
Copy-Tree (Join-Path $pyHome 'DLLs') (Join-Path $rt 'DLLs') @('__pycache__', 'tcl', 'tk') @('_tkinter.pyd', 'tcl86t.dll', 'tk86t.dll', 'python.cat')
$lic = Join-Path $pyHome 'LICENSE.txt'
if (Test-Path $lic) { Copy-Item -LiteralPath $lic -Destination (Join-Path $rt 'LICENSE-Python.txt') -Force }

# --- 7. scripts (hot-reloadable payload) + assets + docs --------------------
Copy-Tree (Join-Path $repo 'scripts') (Join-Path $dest 'scripts') @('__pycache__') @('*.pyc')
# assets\ holds the UI font (assets\fonts\NotoSansSC-VF.ttf).  Without it the
# engine still runs, but every Chinese glyph renders as a blank box.
if (Test-Path (Join-Path $repo 'assets')) { Copy-Tree (Join-Path $repo 'assets') (Join-Path $dest 'assets') @() @() }
if (Test-Path (Join-Path $repo 'docs')) { Copy-Tree (Join-Path $repo 'docs') (Join-Path $dest 'docs') @() @() }
if (Test-Path (Join-Path $repo 'README.md')) { Copy-Item (Join-Path $repo 'README.md') -Destination $dest -Force }

# --- 8. launcher + readme ---------------------------------------------------
$launcher = @'
@echo off
rem ---------------------------------------------------------------------------
rem  Jingbao launcher.
rem  Points the embedded CPython at the bundled runtime and scripts, then runs
rem  the game.  Nothing here touches the system Python installation.
rem ---------------------------------------------------------------------------
setlocal
chcp 65001 >nul
cd /d "%~dp0"
set "PYTHONHOME=%~dp0runtime"
set "PYTHONUTF8=1"
set "PYTHONIOENCODING=utf-8"
set "JINGBAO_SCRIPTS=%~dp0scripts"
rem  Bevy resolves assets\ relative to this root; without it the UI font is not
rem  found when the game is started by double-clicking instead of via cargo.
set "BEVY_ASSET_ROOT=%~dp0"
set "PATH=%~dp0runtime;%~dp0runtime\DLLs;%PATH%"
"%~dp0jingbao.exe" %*
endlocal
'@
[IO.File]::WriteAllText((Join-Path $dest 'Jingbao.cmd'), $launcher, (New-Object System.Text.ASCIIEncoding))

# The Chinese part is base64 so this script stays pure ASCII: PowerShell 5.1
# reads BOM-less UTF-8 as ANSI and would corrupt any literal CJK text.
$zhB64 = '5pm26IOeIC8gSmluZ2JhbyDigJTigJQg5YWN5a6J6KOF54mICj09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT09PQoKMS4g5Y+M5Ye7IEppbmdiYW8uY21kIOWQr+WKqOOAggoyLiDmnKznm67lvZXoh6rluKbnp4HmnIkgUHl0aG9uIDMuMTQg6L+Q6KGM5pe277yIcnVudGltZVzvvInvvIznm67moIfmnLrlmajkuI3pnIDopoHlronoo4UgUHl0aG9u44CCCjMuIOaDs+WinuaUueWFg+e0oOS4juWPjeW6lOinhOWIme+8jOebtOaOpee8lui+kSBzY3JpcHRzXCDkuIvnmoQgLnB5IOaWh+S7tu+8jAogICDmuLjmiI/ph4zmjIkgRjUg5Y2z5Y+v54Ot6YeN6L2977yM5LiN6ZyA6KaB6YeN5paw57yW6K+R44CCCjQuIOWQr+WKqOWksei0peaXtuivt+aKiuaOp+WItuWPsOmHjOeahOaKpemUmeWPkeWbnu+8m+W4uOingeWOn+WboOaYr+adgOavkui9r+S7tuaLpuaIqu+8jAogICDmiJbmlbTkuKrnm67lvZXooqvmi4bmlaPvvIhqaW5nYmFvLmV4ZSDlv4XpobvlkowgcnVudGltZVzjgIFzY3JpcHRzXCDlnKjlkIzkuIDlsYLvvInjgII='
$zh = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($zhB64))

$howtoEn = @'
Jingbao -- portable Windows build
================================

1. Double-click Jingbao.cmd to start.
2. This folder ships its own private CPython 3.14 runtime (runtime\), so the
   target machine does NOT need Python installed.
3. Edit the .py files under scripts\ to add elements/reactions, then press F5
   in-game to hot-reload.  No recompilation needed.
4. Keep the folder together: jingbao.exe must stay next to runtime\ and scripts\.
5. CPython is redistributed under the PSF license -- see
   runtime\LICENSE-Python.txt.

'@
[IO.File]::WriteAllText((Join-Path $dest 'HOW-TO-RUN.txt'), ($howtoEn + $zh), (New-Object System.Text.UTF8Encoding($true)))

# --- 9. zip -----------------------------------------------------------------
$zip = Join-Path $OutDir 'Jingbao-win64.zip'
if (-not $NoZip) {
  if (Test-Path $zip) { Remove-Item -LiteralPath $zip -Force }
  if (Get-Command tar -ErrorAction SilentlyContinue) {
    Push-Location $OutDir
    try { & tar -a -c -f $zip 'Jingbao' } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { Die "tar failed ($LASTEXITCODE)" }
  } else {
    Compress-Archive -Path $dest -DestinationPath $zip -Force
  }
}

# --- 10. summary ------------------------------------------------------------
$stat = Get-ChildItem $dest -Recurse -File | Measure-Object Length -Sum
Info ("dist: {0} files, {1:N1} MB -> {2}" -f $stat.Count, ($stat.Sum / 1MB), $dest)
if ((Test-Path $zip) -and (-not $NoZip)) { Info ("zip : {0:N1} MB -> {1}" -f ((Get-Item $zip).Length / 1MB), $zip) }
Info "done -- ship the folder (or the zip) as-is."
