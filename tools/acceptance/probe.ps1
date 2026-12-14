# A04 录制对照窗口：把收到的每个鼠标/键盘事件写入 CSV，供“原始操作 vs 回放”对比。
param(
    [Parameter(Mandatory = $true)][string]$LogFile,
    [int]$X = 300,
    [int]$Y = 260
)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
if (-not ('MkaProbe' -as [type])) {
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class MkaProbe {
  [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
}
"@
}

$sw = [Diagnostics.Stopwatch]::StartNew()
$script:buffer = New-Object System.Text.StringBuilder
$script:logPath = $LogFile
Set-Content -Path $LogFile -Value 'kind|detail|x|y|ms' -Encoding utf8

function Write-ProbeLine([string]$kind, [string]$detail, [int]$x, [int]$y) {
    [void]$script:buffer.AppendLine("$kind|$detail|$x|$y|$($sw.ElapsedMilliseconds)")
}

$form = New-Object System.Windows.Forms.Form
$form.Text = 'MKA 测试窗口（专用）'
$form.StartPosition = 'Manual'
$form.Location = New-Object System.Drawing.Point($X, $Y)
$form.Size = New-Object System.Drawing.Size(560, 420)
$form.BackColor = [System.Drawing.Color]::FromArgb(28, 30, 38)
$form.KeyPreview = $true
$form.TopMost = $true

$label = New-Object System.Windows.Forms.Label
$label.Dock = 'Fill'
$label.TextAlign = 'MiddleCenter'
$label.Font = New-Object System.Drawing.Font('Microsoft YaHei UI', 15)
$label.ForeColor = [System.Drawing.Color]::White
$label.Text = "专用测试窗口`n不使用任何真实数据"
$form.Controls.Add($label)

$onDown = {
    param($s, $e)
    $p = $s.PointToClient([System.Windows.Forms.Cursor]::Position)
    Write-ProbeLine 'button_down' $e.Button.ToString() $p.X $p.Y
    $label.Text = "按下：$($e.Button) @ $($p.X),$($p.Y)"
}
$onUp = {
    param($s, $e)
    $p = $s.PointToClient([System.Windows.Forms.Cursor]::Position)
    Write-ProbeLine 'button_up' $e.Button.ToString() $p.X $p.Y
}
$onMove = {
    param($s, $e)
    $p = $s.PointToClient([System.Windows.Forms.Cursor]::Position)
    Write-ProbeLine 'move' '' $p.X $p.Y
}
$onWheel = {
    param($s, $e)
    $p = $s.PointToClient([System.Windows.Forms.Cursor]::Position)
    Write-ProbeLine 'wheel' $e.Delta $p.X $p.Y
}
$onKeyDown = {
    param($s, $e)
    $scan = [MkaProbe]::MapVirtualKey([uint32]$e.KeyValue, 0)
    Write-ProbeLine 'key_down' "vk=$($e.KeyValue);scan=$scan" 0 0
}
$onKeyUp = {
    param($s, $e)
    $scan = [MkaProbe]::MapVirtualKey([uint32]$e.KeyValue, 0)
    Write-ProbeLine 'key_up' "vk=$($e.KeyValue);scan=$scan" 0 0
}

foreach ($target in @($form, $label)) {
    $target.Add_MouseDown($onDown)
    $target.Add_MouseUp($onUp)
    $target.Add_MouseMove($onMove)
    $target.Add_MouseWheel($onWheel)
}
$form.Add_KeyDown($onKeyDown)
$form.Add_KeyUp($onKeyUp)
$label.Add_KeyDown($onKeyDown)
$label.Add_KeyUp($onKeyUp)

$timer = New-Object System.Windows.Forms.Timer
$timer.Interval = 400
$timer.Add_Tick({
    if ($script:buffer.Length -gt 0) {
        Add-Content -Path $script:logPath -Value $script:buffer.ToString().TrimEnd() -Encoding utf8
        [void]$script:buffer.Clear()
    }
})
$timer.Start()

[void][System.Windows.Forms.Application]::Run($form)
