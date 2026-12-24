# 织桥练习场：**真鼠标点击**验收
#
# 为什么需要这个脚本
# ==================
#
# `--bridge-tour` 走的是游戏内部键盘（直接按进 `ButtonInput<KeyCode>`），它能证明
# 「这条代码路径是对的」，但证明不了「鼠标点在那个像素上会触发它」——UI 的拾取、
# 世界→屏幕的坐标映射、DPI 缩放，这三样都绕过去了。
#
# 这个脚本用 Win32 真移动光标、真按下左键，再用游戏日志里「动作 …」那一行断言。
#
# 用法（在项目根）：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\lab_click_check.ps1
#   ... -Outdir records\bridge -KeepAlive（失败时保留窗口便于人看）
#
# 退出码：0 = 全过；1 = 有断言失败；2 = 环境问题（找不到 exe / 窗口）。

param(
    [string]$Exe = 'E:\cargo-target\jingbao\debug\jingbao.exe',
    [string]$Outdir = 'records\bridge',
    [int]$StartupWait = 6,
    [switch]$KeepAlive
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$src = @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class Lab {
  public delegate bool EP(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EP cb, IntPtr l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref P p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, IntPtr e);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr h, bool alt);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rr,B; }
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; }
  public const uint LDOWN=0x0002, LUP=0x0004;
  public static System.Collections.Generic.List<IntPtr> AllHandles(uint pid) {
    var list = new System.Collections.Generic.List<IntPtr>();
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) list.Add(h);
      return true; }, IntPtr.Zero);
    return list; }
  public static IntPtr Find(uint pid, string like) {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p != pid || !IsWindowVisible(h)) return true;
      var sb = new StringBuilder(512); GetWindowText(h, sb, 512);
      if (sb.ToString().Contains(like)) { found = h; return false; }
      return true; }, IntPtr.Zero);
    return found; }
}
"@
Add-Type -TypeDefinition $src

if (-not (Test-Path $Exe)) { Write-Output "找不到可执行文件：$Exe"; exit 2 }
$root = Split-Path -Parent (Split-Path -Parent $PSCommandPath)
if (-not (Test-Path $Outdir)) { New-Item -ItemType Directory -Force -Path $Outdir | Out-Null }
$log = Join-Path $Outdir 'click-check.log'
# 两份都要清：`.err` 是 tracing 的真正出口，残留旧样本会让标定用到上一次的坐标。
Remove-Item $log, "$log.err" -ErrorAction SilentlyContinue

Write-Output "launch: $Exe --bridge-lab"
$p = Start-Process -FilePath $Exe -ArgumentList '--bridge-lab' -WorkingDirectory $root `
    -PassThru -WindowStyle Normal -RedirectStandardOutput $log -RedirectStandardError "$log.err"
Start-Sleep -Seconds $StartupWait

# 这个进程会有不止一个可见窗口（控制台 / 渲染窗口）。按**客户区面积最大**挑渲染窗口，
# 并把候选都打出来 —— 挑错了后面所有坐标都会整体偏移，而且看起来像「点击没反应」。
$hwnd = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds(40)
while ((Get-Date) -lt $deadline) {
    if ($p.HasExited) { Write-Output "游戏提前退出，看 $log.err"; exit 2 }
    $best = 0
    foreach ($h in [Lab]::AllHandles([uint32]$p.Id)) {
        $r = New-Object Lab+R
        [Lab]::GetClientRect($h, [ref]$r) | Out-Null
        $sb = New-Object System.Text.StringBuilder 512
        [Lab]::GetWindowText($h, $sb, 512) | Out-Null
        $area = $r.Rr * $r.B
        Write-Output ("  window {0} {1}x{2} '{3}'" -f $h, $r.Rr, $r.B, $sb.ToString())
        if ($area -gt $best) { $best = $area; $hwnd = $h }
    }
    if ($hwnd -ne [IntPtr]::Zero) { break }
    Start-Sleep -Seconds 1
}
if ($hwnd -eq [IntPtr]::Zero) { Write-Output "找不到游戏窗口"; Stop-Process -Id $p.Id -Force; exit 2 }

# 固定窗口位置与尺寸：练习场就是 1000×620 逻辑像素。
[Lab]::ShowWindow($hwnd, 9) | Out-Null          # 9 = SW_RESTORE
# 钉到一个确定的物理位置：窗口位置每次启动都不同，不钉的话截图会有一半在屏幕外，
# 而且标定用的客户区原点会贴在屏幕边缘上跳。
[Lab]::SetWindowPos($hwnd, [IntPtr]::Zero, 60, 60, 1200, 780, 0x0040) | Out-Null
[Lab]::SwitchToThisWindow($hwnd, $true)
[Lab]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 700

$cr = New-Object Lab+R
[Lab]::GetClientRect($hwnd, [ref]$cr) | Out-Null
$origin = New-Object Lab+P
[Lab]::ClientToScreen($hwnd, [ref]$origin) | Out-Null
$cw = $cr.Rr; $ch = $cr.B
Write-Output ("client: {0}x{1} @ ({2},{3})" -f $cw, $ch, $origin.X, $origin.Y)

function Click-At([int]$sx, [int]$sy, [string]$label) {
    [Lab]::SetCursorPos($sx, $sy) | Out-Null
    Start-Sleep -Milliseconds 220
    [Lab]::mouse_event([Lab]::LDOWN, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 90
    [Lab]::mouse_event([Lab]::LUP, 0, 0, 0, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 420
    Write-Output ("click {0} @ ({1},{2})" -f $label, $sx, $sy)
}

# ---------------------------------------------------------------------------
# 两点标定：**不假设**取景比例
# ---------------------------------------------------------------------------
#
# 取景是「整关一屏」还是「放大到某个 zoom」属于渲染层的实现细节，改一次
# 这个脚本就得跟着改一次。所以这里不硬编码比例，而是先点两下不重要角落，
# 从游戏日志里读回「屏幕坐标 → 世界坐标」，解出仿射再算靶点。
#
# 那次点击如果落在地图空白处，`map_action` 返回 None，不产生任何副作用。
function Parse-ClickSamples {
    $e = "$log.err"
    if (-not (Test-Path $e)) { return @() }
    $out = @()
    foreach ($ln in (Get-Content $e -Encoding UTF8)) {
        if ($ln -match '世界\s+(-?\d+\.\d+),(-?\d+\.\d+)') {
            $out += , @([double]$Matches[1], [double]$Matches[2])
        }
    }
    return $out
}

$probeA = @([int]($origin.X + $cw * 0.30), [int]($origin.Y + $ch * 0.34))
$probeB = @([int]($origin.X + $cw * 0.70), [int]($origin.Y + $ch * 0.62))
Click-At $probeA[0] $probeA[1] '标定点 A'
Click-At $probeB[0] $probeB[1] '标定点 B'
# 日志是异步刷盘的：轮询到两个样本为止，别用固定 sleep 赌。
$samples = @()
for ($i = 0; $i -lt 15; $i++) {
    Start-Sleep -Milliseconds 300
    $samples = Parse-ClickSamples
    if ($samples.Count -ge 2) { break }
}
if ($samples.Count -lt 2) {
    Write-Output "标定失败：日志里只有 $($samples.Count) 个「世界坐标」样本"
    Write-Output "  （看 $log.err 里有没有「点在地图格」）"
    if (-not $KeepAlive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    exit 2
}
$wa = $samples[$samples.Count - 2]
$wb = $samples[$samples.Count - 1]
$bx = ($wb[0] - $wa[0]) / ($probeB[0] - $probeA[0])
$ax = $wa[0] - $bx * $probeA[0]
$dy = ($wb[1] - $wa[1]) / ($probeB[1] - $probeA[1])
$cy = $wa[1] - $dy * $probeA[1]
Write-Output ("标定：世界x = {0:N5}*sx + {1:N2}   世界y = {2:N5}*sy + {3:N2}" -f $bx, $ax, $dy, $cy)
Write-Output ("      => {0:N2} px/格（水平）  {1:N2} px/格（垂直）" -f (1.0 / $bx), ([Math]::Abs(1.0 / $dy)))

# 格 (gx,gy) 的世界坐标：格中心 (gx+0.5, -(gy+0.5))
function Screen-Of([double]$cellX, [double]$cellY) {
    $wx = $cellX + 0.5
    $wy = -($cellY + 0.5)
    return @([int](($wx - $ax) / $bx), [int](($wy - $cy) / $dy))
}

# ---- UI 按钮：底栏 8 个，宽度 84(/112 for 运行) 逻辑像素，间距 6，整行居中 ----
$dpi = $cw / 1000.0
$widths = @(84, 84, 84, 84, 84, 84, 112, 84)
$row = 0
for ($i = 0; $i -lt $widths.Count; $i++) { $row += $widths[$i] }
$row += 6 * ($widths.Count - 1)
$rowLeft = $origin.X + ($cw - $row * $dpi) / 2.0
$btnY = $origin.Y + $ch - (12 + 18) * $dpi          # 底栏 padding 12 + 按钮高 36 的一半
function Button-Center([int]$index) {
    $off = 0
    for ($i = 0; $i -lt $index; $i++) { $off += $widths[$i] + 6 }
    return @([int]($rowLeft + ($off + $widths[$index] / 2.0) * $dpi), [int]$btnY)
}

# 练习场世界坐标（局部 (0,0) = 左桥头地面，原点 O=(72,42)）
$O = @(72, 42)
$seatL = Screen-Of ($O[0] + 0) ($O[1] - 2)      # 左印座
$gap = Screen-Of ($O[0] + 6) ($O[1] + 5)        # 时钟环缺口
$probe = Screen-Of ($O[0] + 9) ($O[1] + 10)     # 取样点

$checks = @()

# 1) 点左印座 → 手动试施一次
Click-At $seatL[0] $seatL[1] '左印座'
$checks += @{ name = '点印座 → 手动试施'; want = '动作 Cast(Left)' }
# 2) 点缺口 → 补线
Click-At $gap[0] $gap[1] '时钟环缺口'
$checks += @{ name = '点缺口 → 补线'; want = '动作 Wire' }
# 3) 点取样点 → 启动时钟
Click-At $probe[0] $probe[1] '取样点'
$checks += @{ name = '点取样点 → 启停时钟'; want = '动作 Run' }
# 4) 点 UI「镜像 M」按钮（索引 2）
$b = Button-Center 2
Click-At $b[0] $b[1] 'UI 按钮 镜像'
$checks += @{ name = '点 UI 按钮 → 镜像'; want = '动作 Mirror' }
# 5) 点 UI「反馈 F」按钮（索引 3）
$b = Button-Center 3
Click-At $b[0] $b[1] 'UI 按钮 反馈'
$checks += @{ name = '点 UI 按钮 → 反馈'; want = '动作 Feedback' }

# 截图留证（用系统截屏，只截客户区）
Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap $cw, $ch
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($origin.X, $origin.Y, 0, 0, $bmp.Size)
$g.Dispose()
$shot = Join-Path (Get-Item $Outdir).FullName 'click-check.png'
$bmp.Save($shot, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Output "saved: $shot"

if (-not $KeepAlive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 300

$lines = @()
if (Test-Path $log) { $lines = Get-Content $log -Encoding UTF8 }
$all = ($lines -join "`n") + "`n" + ((Get-Content "$log.err" -Encoding UTF8 -ErrorAction SilentlyContinue) -join "`n")

$fail = 0
Write-Output ""
Write-Output "==== 断言 ===="
foreach ($c in $checks) {
    $hit = $all.Contains($c.want)
    if ($hit) { Write-Output ("  PASS  {0}  ({1})" -f $c.name, $c.want) }
    else { Write-Output ("  FAIL  {0}  期望日志含 {1}" -f $c.name, $c.want); $fail++ }
}

# 动作行总览（便于人看点击顺序是否正确）
Write-Output ""
Write-Output "==== 日志里的动作序列 ===="
$errLines = @()
if (Test-Path "$log.err") { $errLines = Get-Content "$log.err" -Encoding UTF8 }
$errLines | Select-String -Pattern '动作 ' | ForEach-Object { Write-Output ("  " + $_.Line) }

if ($fail -eq 0) { Write-Output "`nCLICK CHECK PASS"; exit 0 }
Write-Output "`nCLICK CHECK FAIL ($fail)"; exit 1
