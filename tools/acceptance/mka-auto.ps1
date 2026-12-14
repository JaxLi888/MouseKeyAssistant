# 实机自动化辅助：窗口定位/激活、鼠标键盘注入、截图。仅本会话测试使用。
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms

if (-not ('MkaInput' -as [type])) {
Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class MkaInput {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
  [DllImport("user32.dll")] public static extern short GetAsyncKeyState(int vKey);
  [DllImport("user32.dll")] public static extern bool RegisterHotKey(IntPtr h, int id, uint mods, uint vk);
  [DllImport("user32.dll")] public static extern bool UnregisterHotKey(IntPtr h, int id);
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
}
"@
}

[MkaInput]::SetProcessDPIAware() | Out-Null

function Get-MkaWindow {
    param([int]$ProcessId, [string]$TitleLike)
    $script:found = [IntPtr]::Zero
    $script:foundArea = 0
    $cb = [MkaInput+EnumProc]{
        param($h, $p)
        $wpid = 0
        [void][MkaInput]::GetWindowThreadProcessId($h, [ref]$wpid)
        if ($ProcessId -gt 0 -and $wpid -ne $ProcessId) { return $true }
        $sb = New-Object System.Text.StringBuilder 512
        [void][MkaInput]::GetWindowTextW($h, $sb, 512)
        $title = $sb.ToString()
        if ($TitleLike -and $title -notlike "*$TitleLike*") { return $true }
        if (-not [MkaInput]::IsWindowVisible($h)) { return $true }
        $r = New-Object MkaInput+RECT
        [void][MkaInput]::GetWindowRect($h, [ref]$r)
        $area = ($r.Right - $r.Left) * ($r.Bottom - $r.Top)
        if ($area -gt $script:foundArea) { $script:foundArea = $area; $script:found = $h }
        return $true
    }
    [void][MkaInput]::EnumWindows($cb, [IntPtr]::Zero)
    return $script:found
}

function Get-MkaRect {
    param([IntPtr]$Handle)
    $r = New-Object MkaInput+RECT
    [void][MkaInput]::GetWindowRect($Handle, [ref]$r)
    return @{ Left = $r.Left; Top = $r.Top; Width = ($r.Right - $r.Left); Height = ($r.Bottom - $r.Top) }
}

# Windows 默认拒绝后台进程夺前台：先用一次 ALT 键“解锁”，再 SetForegroundWindow，
# 并用 GetForegroundWindow 校验，失败则重试（最多 6 次）。
function Set-MkaForeground {
    param([IntPtr]$Handle, [int]$Retries = 6)
    [void][MkaInput]::SetWindowPos($Handle, [IntPtr](-1), 0, 0, 0, 0, 0x0001 -bor 0x0002)
    [void][MkaInput]::ShowWindow($Handle, 9)
    for ($i = 0; $i -lt $Retries; $i++) {
        [MkaInput]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)   # ALT down
        [MkaInput]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)   # ALT up
        [void][MkaInput]::SetForegroundWindow($Handle)
        Start-Sleep -Milliseconds 120
        if ([MkaInput]::GetForegroundWindow() -eq $Handle) {
            Start-Sleep -Milliseconds 120
            return $true
        }
    }
    Write-Output "WARN 无法把窗口 $Handle 切到前台（当前前台 $(('{0}' -f [MkaInput]::GetForegroundWindow())))"
    return $false
}

# 窗口内相对坐标 → 屏幕坐标并移动
function Set-MkaCursorInWindow {
    param([IntPtr]$Handle, [double]$Fx, [double]$Fy)
    $rect = Get-MkaRect $Handle
    $x = [int]($rect.Left + $rect.Width * $Fx)
    $y = [int]($rect.Top + $rect.Height * $Fy)
    [void][MkaInput]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 60
    return @{ X = $x; Y = $y }
}

function Invoke-MkaClickAt {
    param([IntPtr]$Handle, [double]$Fx, [double]$Fy, [string]$Button = 'left')
    [void](Set-MkaCursorInWindow -Handle $Handle -Fx $Fx -Fy $Fy)
    $down, $up = switch ($Button) {
        'left' { 0x0002, 0x0004 }
        'right' { 0x0008, 0x0010 }
        'middle' { 0x0020, 0x0040 }
    }
    [MkaInput]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 45
    [MkaInput]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 120
}

function Get-MkaScan([int]$VirtualKey) { return [byte]([MkaInput]::MapVirtualKey([uint32]$VirtualKey, 0))
}

function Invoke-MkaKey {
    param([int]$VirtualKey, [int]$HoldMs = 40, [int[]]$Modifiers = @())
    foreach ($m in $Modifiers) { [MkaInput]::keybd_event([byte]$m, (Get-MkaScan $m), 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 25 }
    $scanKey = Get-MkaScan $VirtualKey
    [MkaInput]::keybd_event([byte]$VirtualKey, $scanKey, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds $HoldMs
    [MkaInput]::keybd_event([byte]$VirtualKey, $scanKey, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 25
    foreach ($m in $Modifiers) { [MkaInput]::keybd_event([byte]$m, (Get-MkaScan $m), 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 20 }
}

function Invoke-MkaKeyDown { param([int]$VirtualKey) [MkaInput]::keybd_event([byte]$VirtualKey, (Get-MkaScan $VirtualKey), 0, [UIntPtr]::Zero) }
function Invoke-MkaKeyUp { param([int]$VirtualKey) [MkaInput]::keybd_event([byte]$VirtualKey, (Get-MkaScan $VirtualKey), 2, [UIntPtr]::Zero) }

function Invoke-MkaWheel {
    param([int]$Delta)
    $dw = if ($Delta -lt 0) { [uint32](4294967296 + $Delta) } else { [uint32]$Delta }
    [MkaInput]::mouse_event(0x0800, 0, 0, $dw, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 60
}

# 用 SendInput 的绝对移动，而不是 SetCursorPos：
# SetCursorPos 不经过输入队列，低层鼠标钩子收不到移动事件，录制时就会丢移动轨迹。
function Invoke-MkaMove {
    param([int]$X, [int]$Y)
    $vx = [MkaInput]::GetSystemMetrics(76)   # SM_XVIRTUALSCREEN
    $vy = [MkaInput]::GetSystemMetrics(77)   # SM_YVIRTUALSCREEN
    $vw = [MkaInput]::GetSystemMetrics(78)   # SM_CXVIRTUALSCREEN
    $vh = [MkaInput]::GetSystemMetrics(79)   # SM_CYVIRTUALSCREEN
    $ax = [int](($X - $vx) * 65535 / [Math]::Max(1, $vw - 1))
    $ay = [int](($Y - $vy) * 65535 / [Math]::Max(1, $vh - 1))
    [MkaInput]::mouse_event(0xC001, $ax, $ay, 0, [UIntPtr]::Zero)   # MOVE | ABSOLUTE | VIRTUALDESK（必须带 VIRTUALDESK，否则高 DPI 下坐标被缩放）
    Start-Sleep -Milliseconds 18
}

# 客户区坐标点击：比例相对客户区，避免标题栏/边框/DPI 变化带来的偏移
function Get-MkaClientRect {
    param([IntPtr]$Handle)
    $cr = New-Object MkaInput+RECT
    [void][MkaInput]::GetClientRect($Handle, [ref]$cr)
    $pt = New-Object MkaInput+POINT
    $pt.X = 0; $pt.Y = 0
    [void][MkaInput]::ClientToScreen($Handle, [ref]$pt)
    return @{ Left = $pt.X; Top = $pt.Y; Width = ($cr.Right - $cr.Left); Height = ($cr.Bottom - $cr.Top) }
}

function Invoke-MkaClickClient {
    param([IntPtr]$Handle, [double]$Fx, [double]$Fy, [string]$Button = 'left')
    $c = Get-MkaClientRect $Handle
    $x = [int]($c.Left + $c.Width * $Fx)
    $y = [int]($c.Top + $c.Height * $Fy)
    [void][MkaInput]::SetCursorPos($x, $y)
    Start-Sleep -Milliseconds 120
    $down, $up = switch ($Button) {
        'left' { 0x0002, 0x0004 }
        'right' { 0x0008, 0x0010 }
        'middle' { 0x0020, 0x0040 }
    }
    [MkaInput]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 50
    [MkaInput]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 200
    return @{ X = $x; Y = $y }
}

# 整屏截图（对话框可能是独立顶层窗口）
function Save-MkaScreen {
    param([string]$OutFile)
    $w = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
    $h = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Output "SCREEN $OutFile"
}

function Save-MkaScreenshot {
    param([IntPtr]$Handle, [string]$OutFile)
    $rect = Get-MkaRect $Handle
    $bmp = New-Object System.Drawing.Bitmap $rect.Width, $rect.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bmp.Size)
    $bmp.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Output "SAVED $OutFile ($($rect.Width)x$($rect.Height))"
}

# 检查热键是否空闲：避免“上一个实例没退出”导致注册失败、录制静默不发生。
function Test-MkaHotkeysFree {
    param([int[]]$VirtualKeys = @(0x75, 0x77, 0x78))
    $script:free = $true
    foreach ($vk in $VirtualKeys) {
        if (-not [MkaInput]::RegisterHotKey([IntPtr]::Zero, 991, 0x4000, [uint32]$vk)) { $script:free = $false }
        else { [void][MkaInput]::UnregisterHotKey([IntPtr]::Zero, 991) }
    }
    return $script:free
}

function Send-MkaClose {
    param([IntPtr]$Handle)
    [void][MkaInput]::PostMessage($Handle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)  # WM_CLOSE
}
