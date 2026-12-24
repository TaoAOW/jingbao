# Capture one screenshot of the running game window.
#
# Why this exists: the game is a console program, so the process' MainWindowHandle
# may be the console, not the Bevy window. F11 sent to the wrong window just
# maximizes the console. This script starts the game, finds the window by title,
# gives it focus, presses F11 (fullscreen) and captures the primary screen.
#
# Usage (from the project root):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\capture.ps1 -Out records\vfx\shot.png
#   ... -Wait 20        startup seconds (terrain painting takes ~1.5 s at 3200x640)
#   ... -Zoom 2         press '+' N times after entering fullscreen
#   ... -NoFullscreen   do not send F11
#   ... -KeepRunning    leave the game running (for a manual look)

param(
    [string]$Out = 'records\vfx\shot.png',
    [string]$Exe = '',
    [string]$GameArgs = '',
    [int]$Wait = 15,
    [int]$Zoom = 0,
    [switch]$NoFullscreen,
    [switch]$NoMaximize,
    [switch]$KeepRunning
)

$ErrorActionPreference = 'Stop'

$src = @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class CapWin {
  public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr h, bool alt);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out CapRect r);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
  [StructLayout(LayoutKind.Sequential)] public struct CapRect { public int L, T, R, B; }
  public const uint LDOWN = 0x0002, LUP = 0x0004, KEYUP = 0x0002;
  public static IntPtr Find(uint pid, string like) {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != pid || !IsWindowVisible(h)) return true;
      var sb = new StringBuilder(512); GetWindowText(h, sb, 512);
      if (sb.ToString().Contains(like)) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
}
"@
Add-Type -TypeDefinition $src
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

$root = Split-Path -Parent (Split-Path -Parent $PSCommandPath)
if ([string]::IsNullOrWhiteSpace($Exe)) {
    $candidates = @(
        'E:\cargo-target\jingbao\debug\jingbao.exe',
        (Join-Path $root 'target\debug\jingbao.exe')
    )
    $Exe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Exe -or -not (Test-Path $Exe)) {
    throw "jingbao.exe not found. Build first (cargo build) or pass -Exe."
}

$full = [System.IO.Path]::GetFullPath((Join-Path $root $Out))
$dir = Split-Path -Parent $full
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }

Write-Output "launch: $Exe $GameArgs"
$startArgs = @{
    FilePath = $Exe
    WorkingDirectory = $root
    PassThru = $true
    WindowStyle = 'Hidden'
}
if (-not [string]::IsNullOrWhiteSpace($GameArgs)) {
    $startArgs['ArgumentList'] = $GameArgs
}
$p = Start-Process @startArgs
Start-Sleep -Seconds $Wait

$hwnd = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds([Math]::Max(20, $Wait + 30))
while ((Get-Date) -lt $deadline) {
    if ($p.HasExited) {
        throw "game exited before opening a window (check the console output: run it without -WindowStyle Hidden)"
    }
    $hwnd = [CapWin]::Find([uint32]$p.Id, 'Jingbao')
    if ($hwnd -ne [IntPtr]::Zero) { break }
    Start-Sleep -Seconds 1
}
if ($hwnd -eq [IntPtr]::Zero) {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    throw "game window not found (title must contain 'Jingbao')"
}

if (-not $NoMaximize) {
    [CapWin]::ShowWindow($hwnd, 3) | Out-Null      # 3 = SW_MAXIMIZE (brings it forward)
}
# 有些机器上 SetForegroundWindow 会被前台锁拦下来（窗口留在后面，F11 打给了别的程序）。
# SwitchToThisWindow 是少数还能绕过前台锁的 API，配合 ShowWindow 足够稳。
[CapWin]::SwitchToThisWindow($hwnd, $true)
[CapWin]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 900

if (-not $NoFullscreen) {
    [CapWin]::keybd_event(0x7A, 0, 0, [IntPtr]::Zero)            # F11
    Start-Sleep -Milliseconds 80
    [CapWin]::keybd_event(0x7A, 0, [CapWin]::KEYUP, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1600
}
for ($i = 0; $i -lt $Zoom; $i++) {
    [CapWin]::keybd_event(0xBB, 0, 0, [IntPtr]::Zero)            # '+'
    Start-Sleep -Milliseconds 80
    [CapWin]::keybd_event(0xBB, 0, [CapWin]::KEYUP, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 400
}
Start-Sleep -Milliseconds 500

$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($b.X, $b.Y, 0, 0, $bmp.Size)
$g.Dispose()
$bmp.Save($full, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Output "saved: $full"

if (-not $KeepRunning) {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
}
