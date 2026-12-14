# A04：真实录制（鼠标全键位/双击/长按/拖动/滚轮/键盘/组合键/交替）→ 停止 → GUI 保存
param(
    [string]$Workspace = $PSScriptRoot,
    [string]$SavePath = 'D:\tmp\a04-record.mka'
)
$ErrorActionPreference = 'Stop'
. (Join-Path $Workspace 'mka-auto.ps1')
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }
New-Item -ItemType Directory -Force -Path (Split-Path $SavePath) | Out-Null
Remove-Item $SavePath -ErrorAction SilentlyContinue
$origLog = Join-Path $Workspace 'a04-original.csv'
Remove-Item $origLog -ErrorAction SilentlyContinue

. (Join-Path $Workspace 'mka-auto.ps1')
Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
Start-Sleep -Milliseconds 800
if (-not (Test-MkaHotkeysFree)) { Write-Output 'HOTKEYS_BUSY'; exit 2 }
$env:MKA_RECORD_INJECTED = '1'
$app = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 3
$probeArgs = "-NoProfile -STA -File `"$Workspace\probe.ps1`" -LogFile `"$origLog`" -X 300 -Y 260"
$probe = Start-Process -FilePath 'pwsh' -ArgumentList $probeArgs -PassThru
Start-Sleep -Seconds 3

$probeWin = Get-MkaWindow -ProcessId $probe.Id
if ($probeWin -eq [IntPtr]::Zero) { Write-Output 'NO_PROBE'; exit 1 }
Set-MkaForeground $probeWin
$rect = Get-MkaRect $probeWin
$client = Get-MkaClientRect $probeWin
$cx = [int]($client.Left + $client.Width / 2)
$cy = [int]($client.Top + $client.Height / 2)

Write-Output '-- 开始录制（F8）'
Invoke-MkaKey -VirtualKey 0x77 -HoldMs 60
Start-Sleep -Milliseconds 600

Write-Output '-- 左键'
Invoke-MkaMove ($cx - 120) ($cy - 80)
Invoke-MkaClickAt -Handle $probeWin -Fx 0.30 -Fy 0.28 -Button left
Start-Sleep -Milliseconds 150

Write-Output '-- 中键'
Invoke-MkaClickAt -Handle $probeWin -Fx 0.50 -Fy 0.28 -Button middle
Start-Sleep -Milliseconds 150

Write-Output '-- 右键'
Invoke-MkaClickAt -Handle $probeWin -Fx 0.70 -Fy 0.28 -Button right
Start-Sleep -Milliseconds 150

Write-Output '-- 双击'
Invoke-MkaClickAt -Handle $probeWin -Fx 0.30 -Fy 0.45 -Button left
Start-Sleep -Milliseconds 70
Invoke-MkaClickAt -Handle $probeWin -Fx 0.30 -Fy 0.45 -Button left
Start-Sleep -Milliseconds 200

Write-Output '-- 长按 400ms'
[void](Set-MkaCursorInWindow -Handle $probeWin -Fx 0.50 -Fy 0.45)
[MkaInput]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 400
[MkaInput]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 200

Write-Output '-- 拖动'
$startX = [int]($client.Left + 0.20 * $client.Width)
$startY = [int]($client.Top + 0.70 * $client.Height)
Invoke-MkaMove $startX $startY
[MkaInput]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
for ($i = 1; $i -le 12; $i++) {
    Invoke-MkaMove ([int]($startX + ($i * 18))) ([int]($startY - ($i * 8)))
}
[MkaInput]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
Start-Sleep -Milliseconds 200

Write-Output '-- 滚轮 +120 x2 / -120'
Invoke-MkaWheel 120
Invoke-MkaWheel 120
Start-Sleep -Milliseconds 120
Invoke-MkaWheel -120
Start-Sleep -Milliseconds 200

Write-Output '-- 单键 A'
Invoke-MkaKey -VirtualKey 0x41 -HoldMs 60
Start-Sleep -Milliseconds 150

Write-Output '-- 长按 B 400ms'
Invoke-MkaKey -VirtualKey 0x42 -HoldMs 400
Start-Sleep -Milliseconds 150

Write-Output '-- Ctrl+A'
Invoke-MkaKey -VirtualKey 0x41 -HoldMs 60 -Modifiers @(0x11)
Start-Sleep -Milliseconds 200

Write-Output '-- 交替：移动→点击→按键→移动'
Invoke-MkaMove ($cx + 40) ($cy + 40)
Invoke-MkaClickAt -Handle $probeWin -Fx 0.60 -Fy 0.62 -Button left
Invoke-MkaKey -VirtualKey 0x43 -HoldMs 50
Invoke-MkaMove ($cx - 60) ($cy + 60)
Start-Sleep -Milliseconds 900

Write-Output '-- 停止录制（F8）'
Invoke-MkaKey -VirtualKey 0x77 -HoldMs 60
Start-Sleep -Seconds 1

Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 500

# GUI 保存：切到“键鼠录制”页 → 点“保存” → 在文件对话框输入路径 → 回车
$appWin = Get-MkaWindow -ProcessId $app.Id
if ($appWin -eq [IntPtr]::Zero) { Write-Output 'NO_APP'; exit 1 }
Set-MkaForeground $appWin
Start-Sleep -Milliseconds 500
Invoke-MkaClickClient -Handle $appWin -Fx 0.581 -Fy 0.114
Start-Sleep -Milliseconds 500
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $Workspace 'shot-a04-recorded.png')
Invoke-MkaClickClient -Handle $appWin -Fx 0.226 -Fy 0.192
Start-Sleep -Seconds 3
Save-MkaScreen -OutFile (Join-Path $Workspace 'shot-save-dialog-open.png')
Set-Clipboard -Value $SavePath
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.SendKeys]::SendWait('^v')
Start-Sleep -Milliseconds 500
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Start-Sleep -Seconds 2
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $Workspace 'shot-a04-saved.png')

$exists = Test-Path $SavePath
$size = 0
if ($exists) { $size = (Get-Item $SavePath).Length }
Write-Output ("保存结果：{0} 存在={1} 大小={2}" -f $SavePath, $exists, $size)

Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
"--- 原始操作事件统计:"
Get-Content $origLog | Select-Object -Skip 1 | ForEach-Object { ($_ -split '\|')[0] } | Group-Object | Select-Object Name, Count | Format-Table -AutoSize
