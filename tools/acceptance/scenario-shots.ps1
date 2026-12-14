# 截图：八张界面实图（连点页、录制页、录制列表、设置、编译、播放器、连点运行、播放运行）
$ErrorActionPreference = 'Stop'
$ws = $PSScriptRoot
$out = (Join-Path $PSScriptRoot '..\..\dist\截图')
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }
New-Item -ItemType Directory -Force -Path $out | Out-Null
. (Join-Path $ws 'mka-auto.ps1')
$env:MKA_SKIP_TARGET_CHECK = '1'
$env:MKA_DEBUG_LOG = ''

Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
Start-Sleep -Milliseconds 800

# 对照窗口放到右侧，避免遮挡主程序
$probe = Start-Process -FilePath 'pwsh' -ArgumentList "-NoProfile -STA -File `"$ws\probe.ps1`" -LogFile `"$ws\shot-probe.csv`" -X 1480 -Y 120" -PassThru
Start-Sleep -Seconds 2
$app = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 3
$appWin = Get-MkaWindow -ProcessId $app.Id
$probeWin = Get-MkaWindow -ProcessId $probe.Id

# 主窗口挪到左侧，便于整窗截图
# 只移动不改尺寸（尺寸小于布局最小宽度会导致控件被裁剪）
[MkaInput]::SetWindowPos($appWin, [IntPtr](-1), 40, 60, 0, 0, 0x0001 -bor 0x0040) | Out-Null
Set-MkaForeground $appWin | Out-Null
Start-Sleep -Milliseconds 600
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '01-鼠标连点主界面.png')

# 录制页 + 打开示例文档，得到带操作列表的界面
Invoke-MkaClickClient -Handle $appWin -Fx 0.581 -Fy 0.114 | Out-Null
Start-Sleep -Milliseconds 500
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '02-键鼠录制主界面.png')

Invoke-MkaClickClient -Handle $appWin -Fx 0.102 -Fy 0.192 | Out-Null
Start-Sleep -Seconds 3
Set-Clipboard -Value 'D:\tmp\a04-record.mka'
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.SendKeys]::SendWait('^v')
Start-Sleep -Milliseconds 350
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
Start-Sleep -Seconds 2
Set-MkaForeground $appWin | Out-Null
Start-Sleep -Milliseconds 500
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '03-录制完成操作列表.png')

# 设置对话框
Invoke-MkaClickClient -Handle $appWin -Fx 0.904 -Fy 0.192 | Out-Null
Start-Sleep -Milliseconds 800
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '04-设置窗口.png')
# 关闭设置：点“关闭”按钮（对话框右下）
Invoke-MkaClickClient -Handle $appWin -Fx 0.714 -Fy 0.856 | Out-Null
Start-Sleep -Milliseconds 500

# 编译导出窗口
Invoke-MkaClickClient -Handle $appWin -Fx 0.775 -Fy 0.192 | Out-Null
Start-Sleep -Milliseconds 900
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '05-编译导出窗口.png')
Invoke-MkaClickClient -Handle $appWin -Fx 0.718 -Fy 0.902 | Out-Null
Start-Sleep -Milliseconds 500

# 连点运行状态：光标移到对照窗口，F6 启动后截图
Set-MkaForeground $probeWin | Out-Null
$c = Get-MkaClientRect $probeWin
Invoke-MkaMove ([int]($c.Left + $c.Width / 2)) ([int]($c.Top + $c.Height / 2))
Start-Sleep -Milliseconds 300
Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50
Start-Sleep -Milliseconds 1200
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '07-连点运行状态.png')
Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50
Start-Sleep -Milliseconds 600

# 播放运行状态：先选目标窗口（点“选择窗口”后把对照窗口切前台）
Invoke-MkaClickClient -Handle $appWin -Fx 0.917 -Fy 0.262 | Out-Null
Start-Sleep -Milliseconds 250
Set-MkaForeground $probeWin | Out-Null
Start-Sleep -Milliseconds 3600
Set-MkaForeground $probeWin | Out-Null
Invoke-MkaKey -VirtualKey 0x78 -HoldMs 50
Start-Sleep -Milliseconds 1500
Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $out '08-播放运行状态.png')
Invoke-MkaKey -VirtualKey 0x78 -HoldMs 50
Start-Sleep -Milliseconds 400

Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 600

# 独立播放器
$player = Start-Process -FilePath 'D:\DSH NEXT\开发\MouseKeyAssistant\dist\示例播放器.exe' -PassThru
Start-Sleep -Seconds 3
$playerWin = Get-MkaWindow -ProcessId $player.Id
[MkaInput]::SetWindowPos($playerWin, [IntPtr](-1), 200, 200, 0, 0, 0x0001 -bor 0x0040) | Out-Null
Set-MkaForeground $playerWin | Out-Null
Start-Sleep -Milliseconds 600
Save-MkaScreenshot -Handle $playerWin -OutFile (Join-Path $out '06-独立播放器窗口.png')
Stop-Process -Id $player.Id -Force

Write-Output "SHOTS:"
Get-ChildItem $out -Filter '*.png' | Sort-Object Name | ForEach-Object { "  $($_.Name)  $($_.Length) 字节" }
