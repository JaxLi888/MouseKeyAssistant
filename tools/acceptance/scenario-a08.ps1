# A08 紧急停止：30 次覆盖不同状态，测量“从收到急停到清理完成”的延迟
$ErrorActionPreference = 'Stop'
$ws = $PSScriptRoot
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }
. (Join-Path $ws 'mka-auto.ps1')
$log = Join-Path $ws 'debug-a08.log'
Remove-Item $log -ErrorAction SilentlyContinue
$env:MKA_DEBUG_LOG = $log
$env:MKA_SKIP_TARGET_CHECK = '1'

Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
Start-Sleep -Milliseconds 600
if (-not (Test-MkaHotkeysFree)) { Write-Output 'HOTKEYS_BUSY'; exit 2 }

# 设置：默认连点高效；播放为无限循环（覆盖无限循环停止）
$cfgDir = Join-Path $env:LOCALAPPDATA 'MouseKeyAssistant'
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
@{
    version = 1; click_button = 0; click_mode = 0; custom_interval_ms = 100
    hotkeys = @{
        clicker = @{ vk = 117; modifiers = 0 }; record = @{ vk = 119; modifiers = 0 }
        playback = @{ vk = 120; modifiers = 0 }; emergency = @{ vk = 122; modifiers = 3 }
    }
    speed_p = 1; speed_q = 1; loop_enabled = $true; play_count = 1; infinite = $true
} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $cfgDir 'settings.json') -Encoding utf8

$app = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 3
$probe = Start-Process -FilePath 'pwsh' -ArgumentList "-NoProfile -STA -File `"$ws\probe.ps1`" -LogFile `"$ws\a08-probe.csv`" -X 300 -Y 260" -PassThru
Start-Sleep -Seconds 3
$appWin = Get-MkaWindow -ProcessId $app.Id
$probeWin = Get-MkaWindow -ProcessId $probe.Id
if ($appWin -eq [IntPtr]::Zero -or $probeWin -eq [IntPtr]::Zero) { Write-Output 'NO_WINDOW'; exit 1 }

function Open-Doc([string]$Path) {
    Set-MkaForeground $appWin | Out-Null
    Start-Sleep -Milliseconds 300
    Invoke-MkaClickClient -Handle $appWin -Fx 0.581 -Fy 0.114 | Out-Null
    Start-Sleep -Milliseconds 300
    Invoke-MkaClickClient -Handle $appWin -Fx 0.102 -Fy 0.192 | Out-Null
    Start-Sleep -Seconds 3
    Set-Clipboard -Value $Path
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.SendKeys]::SendWait('^v')
    Start-Sleep -Milliseconds 350
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Seconds 2
    # 目标窗口：点“选择窗口”后立刻把对照窗口切前台
    Invoke-MkaClickClient -Handle $appWin -Fx 0.917 -Fy 0.262 | Out-Null
    Start-Sleep -Milliseconds 250
    Set-MkaForeground $probeWin | Out-Null
    Start-Sleep -Milliseconds 3600
}

function Send-Emergency { Invoke-MkaKey -VirtualKey 0x7A -HoldMs 60 -Modifiers @(0x11, 0x12) }   # Ctrl+Alt+F11
function Check-Stuck {
    # 返回仍处于按下状态的鼠标键/键盘数量（0 = 没有残留）
    $down = 0
    foreach ($vk in @(0x01, 0x02, 0x04, 0x10, 0x11, 0x41, 0x42, 0x43)) {
        if (([MkaInput]::GetAsyncKeyState($vk) -band 0x8000) -ne 0) { $down++ }
    }
    return $down
}

Open-Doc 'D:\tmp\a04-record.mka'
$stuckTotal = 0
$iterations = @()
for ($i = 1; $i -le 30; $i++) {
    $kind = ''
    if ($i -le 6) { $kind = 'clicker' }
    elseif ($i -le 12) { $kind = 'record' }
    elseif ($i -le 18) { $kind = 'play-inf' }
    elseif ($i -le 22) { $kind = 'longwait' }
    else { $kind = 'drag-combo' }

    switch ($kind) {
        'clicker' {
            Set-MkaForeground $probeWin | Out-Null
            Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50      # F6
            Start-Sleep -Milliseconds 700
        }
        'record' {
            Set-MkaForeground $probeWin | Out-Null
            Invoke-MkaKey -VirtualKey 0x77 -HoldMs 50      # F8
            Start-Sleep -Milliseconds 800
            Invoke-MkaClickAt -Handle $probeWin -Fx 0.4 -Fy 0.4 -Button left
            Start-Sleep -Milliseconds 300
        }
        'play-inf' {
            Set-MkaForeground $probeWin | Out-Null
            Invoke-MkaKey -VirtualKey 0x78 -HoldMs 50      # F9
            Start-Sleep -Milliseconds 1200
        }
        'longwait' {
            if ($i -eq 23) { Open-Doc 'D:\tmp\longwait.mka' }
            Set-MkaForeground $probeWin | Out-Null
            Invoke-MkaKey -VirtualKey 0x78 -HoldMs 50
            Start-Sleep -Milliseconds 900
        }
        'drag-combo' {
            # 播放到含拖动/组合键的片段中途急停
            Set-MkaForeground $probeWin | Out-Null
            Invoke-MkaKey -VirtualKey 0x78 -HoldMs 50
            Start-Sleep -Milliseconds 1500
        }
    }

    $stuckBefore = Check-Stuck
    Send-Emergency
    Start-Sleep -Milliseconds 600
    $stuckAfter = Check-Stuck
    $stuckTotal += $stuckAfter
    $iterations += ("{0}|{1}|stuck_before={2}|stuck_after={3}" -f $i, $kind, $stuckBefore, $stuckAfter)
    Start-Sleep -Milliseconds 300
}

# 收尾：确认还能重新启动任务（连点 1 秒后自行停止由急停完成）
Set-MkaForeground $probeWin | Out-Null
Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50
Start-Sleep -Milliseconds 800
$restartOk = Check-Stuck
Send-Emergency
Start-Sleep -Milliseconds 500

Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue

$iterations | ForEach-Object { Write-Output "ITER|$_" }
Write-Output "STUCK_TOTAL|$stuckTotal"
Write-Output "RESTART_CHECK|$restartOk"

# 解析延迟：EMERGENCY_RECEIVED 与随后的 CLEANUP_DONE
$lines = Get-Content $log
$delays = @()
$pending = $null
foreach ($line in $lines) {
    if ($line -match '\[app (\d+)\] EMERGENCY_RECEIVED') { $pending = [int64]$matches[1] }
    elseif ($line -match '\[app (\d+)\] CLEANUP_DONE') {
        if ($null -ne $pending) { $delays += ([int64]$matches[1] - $pending); $pending = $null }
    }
}
if ($delays.Count -gt 0) {
    $sorted = $delays | Sort-Object
    $avg = ($delays | Measure-Object -Average).Average
    $median = $sorted[[int][Math]::Floor($sorted.Count / 2)]
    $p95 = $sorted[[Math]::Min($sorted.Count - 1, [int][Math]::Floor($sorted.Count * 0.95))]
    $max = ($delays | Measure-Object -Maximum).Maximum
    Write-Output ("DELAY|count={0};avg_us={1:N0};median_us={2};p95_us={3};max_us={4}" -f $delays.Count, $avg, $median, $p95, $max)
} else {
    Write-Output 'DELAY|none'
}
