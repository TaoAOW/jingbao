# Automated playtest: launch -> wait for terrain -> draw a ring with the mouse
# -> press G to seal -> screenshot -> dump the array-related log lines.
#
# Why this exists: arrays are DRAWN. A unit test can prove the recognizer is
# right, but not that "a human drawing it actually makes one". The Python hooks
# only run inside the real game, so this is the only honest check.
#
# NOTE: this file is ASCII-only on purpose. Windows PowerShell 5.1 reads .ps1
# as ANSI unless the file has a UTF-8 BOM, and editors/tools that rewrite the
# file silently drop the BOM -- which turns a Chinese comment into a parse error.
# Keeping the script ASCII makes that class of breakage impossible.
#
# Usage (from the project root):
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\playtest.ps1
#   ... -Keep     leave the game running after the draw (to play by hand)
#   ... -Radius 120

param(
    [string]$Out = 'records\arraytest.png',
    [string]$Log = 'records\playtest.log',
    [int]$Radius = 90,
    [int]$Tool = 1,
    [int]$Gate = 0,
    [int]$WaitAfter = 5000,
    [int]$Prefab = 0,
    [int]$Place2 = 0,
    [int]$Cast = 0,
    [switch]$NoDraw,
    [switch]$Book,
    [int]$Shape = 0,
    [int]$Effect = 0,
    [int]$Zoom = 0,
    [int]$Wait = 60,
    [switch]$Keep
)

$ErrorActionPreference = 'Stop'

$src = @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class PT {
  public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr h, bool alt);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out PT.Pt p);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out PT.Rc p);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref PT.Pt p);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [StructLayout(LayoutKind.Sequential)] public struct Rc { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, IntPtr e);
  [StructLayout(LayoutKind.Sequential)] public struct Pt { public int X, Y; }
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
$exe = 'E:\cargo-target\jingbao\debug\jingbao.exe'
if (-not (Test-Path $exe)) { $exe = Join-Path $root 'target\debug\jingbao.exe' }
if (-not (Test-Path $exe)) { throw "jingbao.exe not found; run cargo build first" }

$logFull = [System.IO.Path]::GetFullPath((Join-Path $root $Log))
$outFull = [System.IO.Path]::GetFullPath((Join-Path $root $Out))
foreach ($f in @($logFull, $outFull)) {
    $d = Split-Path -Parent $f
    if (-not (Test-Path $d)) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
}
if (Test-Path $logFull) { Remove-Item $logFull -Force }

$oldPos = New-Object PT+Pt
[PT]::GetCursorPos([ref]$oldPos) | Out-Null

#
# Re-check the foreground window before every input burst: this machine is in
# active use, a music player can steal the front mid-run, and the symptom is an
# empty log -- which looks like "the game froze" instead of "no input arrived".
function Ensure-Focus($h) {
    for ($i = 0; $i -lt 8; $i++) {
        if ([PT]::GetForegroundWindow() -eq $h) { return $true }
        [PT]::SwitchToThisWindow($h, $true)
        [PT]::SetForegroundWindow($h) | Out-Null
        Start-Sleep -Milliseconds 250
    }
    return ([PT]::GetForegroundWindow() -eq $h)
}

Write-Output "launch: $exe"
$p = Start-Process -FilePath $exe -WorkingDirectory $root -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput $logFull -RedirectStandardError "$logFull.err"

try {
    # ---- 1. wait for the window ----
    $hwnd = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds($Wait)
    while ((Get-Date) -lt $deadline) {
        if ($p.HasExited) { throw "game exited early; see $logFull.err" }
        $hwnd = [PT]::Find([uint32]$p.Id, 'Jingbao')
        if ($hwnd -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 400
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw "window not found" }

    [PT]::ShowWindow($hwnd, 3) | Out-Null
    [PT]::SwitchToThisWindow($hwnd, $true)
    [PT]::SetForegroundWindow($hwnd) | Out-Null
    Start-Sleep -Milliseconds 800

    # fullscreen so that "screen center" == "view center"
    [PT]::keybd_event(0x7A, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 80
    [PT]::keybd_event(0x7A, 0, [uint32]2, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1500

    # terrain painting starts on the first tick and takes ~2 s; give it room
    Start-Sleep -Seconds 7

    # ---- 1.4 client rect: all coordinates below are in *client* space ----
    # Using Screen.Bounds was wrong: this process runs DPI-virtualized, so the
    # reported screen size is not the physical one and the capture came out
    # offset by a few hundred pixels (the drawn circle landed in the corner).
    $rc = New-Object PT+Rc
    [PT]::GetClientRect($hwnd, [ref]$rc) | Out-Null
    $org = New-Object PT+Pt
    [PT]::ClientToScreen($hwnd, [ref]$org) | Out-Null
    $cx = $org.X + [int](($rc.R - $rc.L) / 2)
    $cy = $org.Y + [int](($rc.B - $rc.T) / 2)

    if (-not (Ensure-Focus $hwnd)) { throw 'lost focus (another window is in front)' }

    # ---- 1.5 pick the brush: B cycles cinnabar -> wire -> gate_and -> gate_xor ----
    # The brush material can be changed by Tab/wheel, so never assume it.
    # -Tool N = press B N times (0 = 朱砂, 1 = 银线, 2 = 赤铜, 3 = 玄铁).
    for ($k = 0; $k -lt $Tool; $k++) {
        [PT]::keybd_event(0x42, 0, 0, [IntPtr]::Zero)             # B
        Start-Sleep -Milliseconds 80
        [PT]::keybd_event(0x42, 0, [uint32]2, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 350
    }

    if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before drawing' }

    if ($NoDraw) {
        Start-Sleep -Milliseconds 200
    }
    elseif ($Prefab -gt 0) {
        # ---- 2p. prefab mode: P cycles the stamp, one click lays it ----
        for ($k = 0; $k -lt $Prefab; $k++) {
            [PT]::keybd_event(0x50, 0, 0, [IntPtr]::Zero)         # P
            Start-Sleep -Milliseconds 80
            [PT]::keybd_event(0x50, 0, [uint32]2, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 300
        }
        if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before placing' }
        [PT]::SetCursorPos($cx, $cy) | Out-Null
        Start-Sleep -Milliseconds 150
        [PT]::mouse_event([uint32]2, 0, 0, 0, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 150
        [PT]::mouse_event([uint32]4, 0, 0, 0, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 400
        if ($Place2 -gt 0) {
            # 第二次放置：换到另一个预制件，放在右边 60px，用来测「接上」
            for ($k = 0; $k -lt $Place2; $k++) {
                [PT]::keybd_event(0x50, 0, 0, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 80
                [PT]::keybd_event(0x50, 0, [uint32]2, [IntPtr]::Zero)
                Start-Sleep -Milliseconds 300
            }
            [PT]::SetCursorPos($cx + 25, $cy) | Out-Null
            Start-Sleep -Milliseconds 150
            [PT]::mouse_event([uint32]2, 0, 0, 0, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 150
            [PT]::mouse_event([uint32]4, 0, 0, 0, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 400
        }
    }
    else {
        # ---- 2. draw a ring with the mouse ----
        [PT]::SetCursorPos($cx + $Radius, $cy) | Out-Null
        Start-Sleep -Milliseconds 60
        [PT]::mouse_event([uint32]2, 0, 0, 0, [IntPtr]::Zero)     # left button down

        $steps = 96
        for ($i = 1; $i -le $steps; $i++) {
            $t = 2 * [Math]::PI * $i / $steps
            $x = [int]($cx + $Radius * [Math]::Cos($t))
            $y = [int]($cy + $Radius * [Math]::Sin($t))
            # only move the cursor: the button stays down, the game paints every frame
            [PT]::SetCursorPos($x, $y) | Out-Null
            Start-Sleep -Milliseconds 22
        }
        Start-Sleep -Milliseconds 80
        [PT]::mouse_event([uint32]4, 0, 0, 0, [IntPtr]::Zero)     # left button up
        Start-Sleep -Milliseconds 300
    }

    if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before sealing' }

    # ---- 3. seal ----
    if ($Gate -gt 0) {
        # Paint ONE cell of a gate material at the bottom of the ring.
        # 赤铜 (AND) should stop the pulse there; 玄铁 (XOR) should pass it.
        for ($k = 0; $k -lt $Gate; $k++) {
            [PT]::keybd_event(0x42, 0, 0, [IntPtr]::Zero)             # B
            Start-Sleep -Milliseconds 80
            [PT]::keybd_event(0x42, 0, [uint32]2, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 350
        }
        [PT]::SetCursorPos($cx, $cy + $Radius) | Out-Null
        Start-Sleep -Milliseconds 120
        [PT]::mouse_event([uint32]2, 0, 0, 0, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 150
        [PT]::mouse_event([uint32]4, 0, 0, 0, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 300
    }

    if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before sealing' }

    if ($Shape -gt 0 -or $Effect -gt 0) {
        if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before modifiers' }
        for ($k = 0; $k -lt $Shape; $k++) {
            [PT]::keybd_event(0x59, 0, 0, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 70
            [PT]::keybd_event(0x59, 0, [uint32]2, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 220
        }
        for ($k = 0; $k -lt $Effect; $k++) {
            [PT]::keybd_event(0x55, 0, 0, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 70
            [PT]::keybd_event(0x55, 0, [uint32]2, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 220
        }
    }

    if ($Cast -gt 0) {
        if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before cast' }
        [PT]::SetCursorPos($cx + 120, $cy - 40) | Out-Null
        Start-Sleep -Milliseconds 120
        for ($k = 0; $k -lt $Cast; $k++) {
            [PT]::keybd_event(0x54, 0, 0, [IntPtr]::Zero)      # T
            Start-Sleep -Milliseconds 60
            [PT]::keybd_event(0x54, 0, [uint32]2, [IntPtr]::Zero)
            Start-Sleep -Milliseconds 700
        }
        Start-Sleep -Milliseconds 250
    }

    if ($Book) {
        if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before book' }
        [PT]::keybd_event(0x56, 0, 0, [IntPtr]::Zero)     # V
        Start-Sleep -Milliseconds 60
        [PT]::keybd_event(0x56, 0, [uint32]2, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 700
    }

    # ---- 3. seal ----
    [PT]::keybd_event(0x47, 0, 0, [IntPtr]::Zero)             # G
    Start-Sleep -Milliseconds 80
    [PT]::keybd_event(0x47, 0, [uint32]2, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 600

    if (-not (Ensure-Focus $hwnd)) { throw 'lost focus before fire' }

    # ---- 3.5 vent steam so the ring has something to condense ----
    # 'L' vents a puff of steam at the hero. The mouse route was unreliable here
    # (under DPI virtualisation the screen->world mapping put the click outside
    # the ring), and this step is meant to test the ARRAY, not the cursor.
    [PT]::keybd_event(0x4C, 0, 0, [IntPtr]::Zero)             # L
    Start-Sleep -Milliseconds 80
    [PT]::keybd_event(0x4C, 0, [uint32]2, [IntPtr]::Zero)
    Start-Sleep -Milliseconds $WaitAfter

    for ($k = 0; $k -lt $Zoom; $k++) {
        [PT]::keybd_event(0xBB, 0, 0, [IntPtr]::Zero)     # '+'
        Start-Sleep -Milliseconds 80
        [PT]::keybd_event(0xBB, 0, [uint32]2, [IntPtr]::Zero)
        Start-Sleep -Milliseconds 350
    }
    Start-Sleep -Milliseconds 400

    # ---- 4. screenshot the client area only ----
    $cw = $rc.R - $rc.L
    $ch = $rc.B - $rc.T
    $bmp = New-Object System.Drawing.Bitmap $cw, $ch
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($org.X, $org.Y, 0, 0, $bmp.Size)
    $g.Dispose()
    $bmp.Save($outFull, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Write-Output "saved: $outFull ($cw x $ch)"
}
finally {
    [PT]::SetCursorPos($oldPos.X, $oldPos.Y) | Out-Null
    if (-not $Keep) {
        if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    }
}

Write-Output '=== array log ==='
if (Test-Path $logFull) {
    Select-String -Path $logFull -Pattern 'SEALED|FIZZLE|HERO|BACKFIRE' |
        ForEach-Object { $_.Line }
}
