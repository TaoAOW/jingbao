# 术式编辑器（工坊）：**真鼠标拖放**验收
#
# 为什么需要这个脚本
# ==================
#
# Codex 的 `--editor-tour` 是「无窗口 Bevy 实例注入位置与按键」，它证明的是
# 「指针落在这些设计坐标上时逻辑是对的」，但绕过了三件事：
#   · 真实鼠标事件到底有没有被 bevy 收下
#   · 窗口 DPI / 客户区位置 / 信箱边距（letterbox）换算
#   · 按下 → 移动 → 松开 这条**拖拽**链
#
# 这个脚本用 Win32 真移动、真按下、真拖、真松开，再用游戏日志里 `[术式] …` 断言。
#
# 工坊的设计坐标是 512×336，等比缩放并居中（源码 `factor()`）：
#   scale = min(客户区宽/512, 客户区高/336)
#   设计原点在客户区中心 − (256,168)×scale
#
# 用法（项目根）：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\editor_click_check.ps1
#
# 退出码 0 = 全过；1 = 断言失败；2 = 环境问题。

param(
    [string]$Exe = 'E:\cargo-target\jingbao\debug\jingbao.exe',
    [string]$Outdir = 'records\editor',
    [int]$StartupWait = 6,
    [switch]$KeepAlive
)

$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$src = @"
using System;
using System.Collections.Generic;
using System.Text;
using System.Runtime.InteropServices;
public class Ed {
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
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr h, bool alt);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rr,B; }
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; }
  public const uint LDOWN=0x0002, LUP=0x0004, RDOWN=0x0008, RUP=0x0010;
  public static List<IntPtr> AllHandles(uint pid) {
    var list = new List<IntPtr>();
    EnumWindows(delegate(IntPtr h, IntPtr l) {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) list.Add(h);
      return true; }, IntPtr.Zero);
    return list; }
}
"@
Add-Type -TypeDefinition $src

if (-not (Test-Path $Exe)) { Write-Output "找不到可执行文件：$Exe"; exit 2 }
$root = Split-Path -Parent (Split-Path -Parent $PSCommandPath)
if (-not (Test-Path $Outdir)) { New-Item -ItemType Directory -Force -Path $Outdir | Out-Null }
$outFull = (Get-Item $Outdir).FullName
$log = Join-Path $outFull 'editor-click.log'
Remove-Item $log, "$log.err" -ErrorAction SilentlyContinue

Write-Output "launch: $Exe --spell-editor"
$p = Start-Process -FilePath $Exe -ArgumentList '--spell-editor' -WorkingDirectory $root `
    -PassThru -WindowStyle Normal -RedirectStandardOutput $log -RedirectStandardError "$log.err"
Start-Sleep -Seconds $StartupWait

# 这个进程有多个可见窗口（渲染窗口 + 0×0 的辅助窗口），按客户区面积最大挑。
$hwnd = [IntPtr]::Zero
$deadline = (Get-Date).AddSeconds(40)
while ((Get-Date) -lt $deadline) {
    if ($p.HasExited) { Write-Output "游戏提前退出，看 $log.err"; exit 2 }
    $best = 0
    foreach ($h in [Ed]::AllHandles([uint32]$p.Id)) {
        $r = New-Object Ed+R
        [Ed]::GetClientRect($h, [ref]$r) | Out-Null
        if ($r.Rr * $r.B -gt $best) { $best = $r.Rr * $r.B; $hwnd = $h }
    }
    if ($hwnd -ne [IntPtr]::Zero) { break }
    Start-Sleep -Seconds 1
}
if ($hwnd -eq [IntPtr]::Zero) { Write-Output "找不到游戏窗口"; Stop-Process -Id $p.Id -Force; exit 2 }

[Ed]::ShowWindow($hwnd, 9) | Out-Null
# 钉死位置尺寸：窗口每次启动位置都不同，不钉的话截图会有一半在屏幕外。
[Ed]::SetWindowPos($hwnd, [IntPtr]::Zero, 60, 60, 1200, 780, 0x0040) | Out-Null
[Ed]::SwitchToThisWindow($hwnd, $true)
[Ed]::SetForegroundWindow($hwnd) | Out-Null
Start-Sleep -Milliseconds 900

$cr = New-Object Ed+R
[Ed]::GetClientRect($hwnd, [ref]$cr) | Out-Null
$origin = New-Object Ed+P
[Ed]::ClientToScreen($hwnd, [ref]$origin) | Out-Null
$cw = $cr.Rr; $ch = $cr.B
Write-Output ("client: {0}x{1} @ ({2},{3})" -f $cw, $ch, $origin.X, $origin.Y)

# 512×336 设计坐标 → 屏幕（等比 + 居中）
$DW = 512.0; $DH = 336.0
$scale = [Math]::Min($cw / $DW, $ch / $DH)
$dx = $origin.X + ($cw - $DW * $scale) / 2.0
$dy = $origin.Y + ($ch - $DH * $scale) / 2.0
Write-Output ("design scale = {0:N3} px/unit, origin = ({1:N1},{2:N1})" -f $scale, $dx, $dy)

function S([double]$x, [double]$y) { return @([int]($dx + $x * $scale), [int]($dy + $y * $scale)) }

function Move-To([int]$sx, [int]$sy) {
    [Ed]::SetCursorPos($sx, $sy) | Out-Null
    Start-Sleep -Milliseconds 90
}
function Down([uint32]$flag) { [Ed]::mouse_event($flag, 0, 0, 0, [IntPtr]::Zero); Start-Sleep -Milliseconds 90 }
function Click([int]$sx, [int]$sy, [string]$label, [uint32]$down = [Ed]::LDOWN, [uint32]$up = [Ed]::LUP) {
    Move-To $sx $sy
    Down $down
    Down $up
    Start-Sleep -Milliseconds 420
    Write-Output ("click {0} @ ({1},{2})" -f $label, $sx, $sy)
}

# ---- 命中盒来自 src/bridge/studio.rs 的 KEYS（设计坐标，含宽高）----
# Map(1) = (172,7,67,19)   Probe = (445,59,54,19)
# Select(0) = (64,244,51,45)  Select(2) = (176,244,51,45)   Run = (416,302,87,23)
$map1 = S (172 + 33) (7 + 9)
$probe = S (445 + 27) (59 + 9)
$card0 = S (64 + 25) (244 + 22)
$card2 = S (176 + 25) (244 + 22)
$run = S (416 + 43) (302 + 11)

$checks = @()

Click $map1[0] $map1[1] '地图 2'
$checks += @{ name = '点地图标签 → 切图'; want = '[术式] Map(1)' }

Click $probe[0] $probe[1] '探针'
$checks += @{ name = '点探针 → 轮换来源'; want = '[术式] Probe' }

# ---- 真拖拽：按住卡 0，分步移动到卡 2，松开 ----
Move-To $card0[0] $card0[1]
Down ([Ed]::LDOWN)
for ($t = 1; $t -le 6; $t++) {
    Move-To ([int]($card0[0] + ($card2[0] - $card0[0]) * $t / 6.0)) $card0[1]
}
Down ([Ed]::LUP)
Start-Sleep -Milliseconds 500
Write-Output ("drag card0 -> card2 @ ({0},{1}) → ({2},{3})" -f $card0[0], $card0[1], $card2[0], $card2[1])
$checks += @{ name = '拖拽卡 0 到卡 2 → 换位'; want = '[术式] Move(2)' }

# ---- 地图格：左键设锚点（验证设计坐标 → 格索引的逆映射）----
# pos(p) = (175 + 13p.x, 131 + 13p.y)，格心再 +6；所以 (0,0) 的设计坐标是 (181,137)。
$tile00 = S 181 137
Click $tile00[0] $tile00[1] '地图格 (0,0)'
$checks += @{ name = '点地图格 → 设锚点 (0,0)'; want = 'Anchor(Vec2i { x: 0, y: 0 })' }

# ---- 右键：反查「这一格是哪张卡的落点」----
# `pointer(inspect=true)` 只在这格恰好是某张卡的落点时返回 `Inspect(i)`，否则什么都不做。
# 刚把锚点设到 (0,0)，它正好是卡 0 的落点，所以这里应该回 `Inspect(0)`。
# 注意：右键**卡槽**命中 `Select`，不会进这条路径 —— 我第一版就打错在这里。
Click $tile00[0] $tile00[1] '右键落点格' ([Ed]::RDOWN) ([Ed]::RUP)
$checks += @{ name = '右键落点格 → 反查卡 0'; want = '[术式] Inspect(0)' }

Click $run[0] $run[1] '运行'
$checks += @{ name = '点运行 → 执行'; want = '[术式] Run' }

# ---- 截图 ----
Add-Type -AssemblyName System.Drawing
$bmp = New-Object System.Drawing.Bitmap $cw, $ch
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($origin.X, $origin.Y, 0, 0, $bmp.Size)
$g.Dispose()
$shot = Join-Path $outFull 'click-check.png'
$bmp.Save($shot, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Output "saved: $shot"

if (-not $KeepAlive) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 400

$err = @()
if (Test-Path "$log.err") { $err = Get-Content "$log.err" -Encoding UTF8 }
$all = ($err -join "`n") + "`n" + ((Get-Content $log -Encoding UTF8 -ErrorAction SilentlyContinue) -join "`n")

$fail = 0
Write-Output ""
Write-Output "==== 断言 ===="
foreach ($c in $checks) {
    if ($all.Contains($c.want)) { Write-Output ("  PASS  {0}  ({1})" -f $c.name, $c.want) }
    else { Write-Output ("  FAIL  {0}  期望日志含 {1}" -f $c.name, $c.want); $fail++ }
}

Write-Output ""
Write-Output "==== 日志里的动作序列 ===="
$err | Select-String -Pattern '\[术式\]' | ForEach-Object { Write-Output ("  " + $_.Line) }

if ($fail -eq 0) { Write-Output "`nEDITOR CLICK CHECK PASS"; exit 0 }
Write-Output "`nEDITOR CLICK CHECK FAIL ($fail)"; exit 1
