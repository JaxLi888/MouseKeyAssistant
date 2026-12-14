# A11 长期运行：连点 100ms 连续跑 60 分钟，采样 CPU/内存/线程/句柄/点击频率，最后做启停回收检查
param([int]$Minutes = 60, [int]$IntervalSec = 300)
$ErrorActionPreference = 'Stop'
$ws = $PSScriptRoot
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }
. (Join-Path $ws 'mka-auto.ps1')
$env:MKA_SKIP_TARGET_CHECK = '1'
$env:MKA_DEBUG_LOG = Join-Path $ws 'debug-a11.log'

$cfgDir = Join-Path $env:LOCALAPPDATA 'MouseKeyAssistant'
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
@{
    version = 1; click_button = 0; click_mode = 0; custom_interval_ms = 100
    hotkeys = @{
        clicker = @{ vk = 117; modifiers = 0 }; record = @{ vk = 119; modifiers = 0 }
        playback = @{ vk = 120; modifiers = 0 }; emergency = @{ vk = 122; modifiers = 3 }
    }
    speed_p = 1; speed_q = 1; loop_enabled = $false; play_count = 1; infinite = $false
} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $cfgDir 'settings.json') -Encoding utf8

Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
Start-Sleep -Milliseconds 800
if (-not (Test-MkaHotkeysFree)) { Write-Output 'HOTKEYS_BUSY'; exit 2 }

$probeLog = Join-Path $ws 'a11-probe.csv'
Remove-Item $probeLog -ErrorAction SilentlyContinue
$app = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 3
$probe = Start-Process -FilePath 'pwsh' -ArgumentList "-NoProfile -STA -File `"$ws\probe.ps1`" -LogFile `"$probeLog`" -X 300 -Y 260" -PassThru
Start-Sleep -Seconds 3
$probeWin = Get-MkaWindow -ProcessId $probe.Id
Set-MkaForeground $probeWin | Out-Null
$c = Get-MkaClientRect $probeWin
Invoke-MkaMove ([int]($c.Left + $c.Width / 2)) ([int]($c.Top + $c.Height / 2))
Start-Sleep -Milliseconds 300

function Sample-App([string]$label, [int]$linesAtStart = -1) {
    Start-Sleep -Milliseconds 200
    $p = Get-Process -Id $app.Id -ErrorAction SilentlyContinue
    if (-not $p) { Write-Output "SAMPLE|$label|PROCESS_GONE"; return }
    $cpu = [Math]::Round($p.CPU, 2)
    $ws_mb = [Math]::Round($p.WorkingSet64 / 1MB, 1)
    $priv = [Math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    $threads = $p.Threads.Count
    $handles = $p.HandleCount
    $respond = 'yes'
    if ($p.MainWindowHandle -ne 0) {
        $p.Refresh()
        if ($p.Responding -eq $false) { $respond = 'no' }
    } else { $respond = 'no-window' }
    # 点击频率：10 秒内对照窗口收到多少次按下
    $rate = ''
    if ($linesAtStart -ge 0) {
        $before = (Get-Content $probeLog | Measure-Object -Line).Lines
        Start-Sleep -Seconds 10
        $after = (Get-Content $probeLog | Measure-Object -Line).Lines
        $downs = 0
        $tail = Get-Content $probeLog | Select-Object -Last ($after - $before)
        $downs = ($tail | Where-Object { $_ -match '^button_down' }).Count
        $rate = [Math]::Round($downs / 10.0, 2)
    }
    Write-Output ("SAMPLE|{0}|cpu_s={1}|ws_mb={2}|private_mb={3}|threads={4}|handles={5}|responding={6}|clicks_per_s={7}" -f $label, $cpu, $ws_mb, $priv, $threads, $handles, $respond, $rate)
}

Sample-App 'startup'
Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50
Start-Sleep -Seconds 2
Sample-App 't+0min_rate' 0

$start = Get-Date
$next = $start.AddSeconds($IntervalSec)
$elapsedMin = 0
while (((Get-Date) - $start).TotalMinutes -lt $Minutes) {
    if ((Get-Date) -ge $next) {
        $elapsedMin = [int]((Get-Date) - $start).TotalMinutes
        Sample-App ("t+{0}min" -f $elapsedMin) 0
        $next = (Get-Date).AddSeconds($IntervalSec)
    }
    Start-Sleep -Seconds 5
}

Sample-App 'before_stop' 0
Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50
Start-Sleep -Seconds 2
Sample-App 'after_stop'

# 启停 20 次，检查资源回收
$beforeCycle = Get-Process -Id $app.Id
$h0 = $beforeCycle.HandleCount
$t0 = $beforeCycle.Threads.Count
for ($i = 1; $i -le 20; $i++) {
    Set-MkaForeground $probeWin | Out-Null
    Invoke-MkaKey -VirtualKey 0x75 -HoldMs 40
    Start-Sleep -Milliseconds 300
    Invoke-MkaKey -VirtualKey 0x75 -HoldMs 40
    Start-Sleep -Milliseconds 300
}
Start-Sleep -Seconds 2
$afterCycle = Get-Process -Id $app.Id
Write-Output ("CYCLE|handles_before={0};handles_after={1};threads_before={2};threads_after={3}" -f $h0, $afterCycle.HandleCount, $t0, $afterCycle.Threads.Count)

Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Write-Output 'A11_DONE'
