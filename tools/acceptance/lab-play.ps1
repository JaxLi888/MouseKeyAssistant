# 播放实验：打开指定 .mka → 选择目标窗口 → F9 播放 → 用对照窗口统计实际回放
param(
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$MkaPath = 'D:\tmp\a04-record.mka',
    [int]$SpeedP = 1,
    [int]$SpeedQ = 1,
    [int]$LoopEnabled = 0,
    [int]$Count = 1,
    [int]$Infinite = 0,
    [int]$TimeoutSec = 40,
    [switch]$SkipOpen
)
$ErrorActionPreference = 'Stop'
$ws = $PSScriptRoot
. (Join-Path $ws 'mka-auto.ps1')
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }

Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
Start-Sleep -Milliseconds 600
if (-not (Test-MkaHotkeysFree)) { Write-Output "RESULT|$Tag|HOTKEYS_BUSY"; exit 2 }

# 设置里写好倍率与循环，程序启动即生效（不必点界面）
$cfgDir = Join-Path $env:LOCALAPPDATA 'MouseKeyAssistant'
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
@{
    version = 1; click_button = 0; click_mode = 0; custom_interval_ms = 100
    hotkeys = @{
        clicker = @{ vk = 117; modifiers = 0 }
        record = @{ vk = 119; modifiers = 0 }
        playback = @{ vk = 120; modifiers = 0 }
        emergency = @{ vk = 122; modifiers = 3 }
    }
    speed_p = $SpeedP; speed_q = $SpeedQ
    loop_enabled = ($LoopEnabled -ne 0); play_count = $Count; infinite = ($Infinite -ne 0)
} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $cfgDir 'settings.json') -Encoding utf8

$replayLog = Join-Path $ws "replay-$Tag.csv"
Remove-Item $replayLog -ErrorAction SilentlyContinue
$app = Start-Process -FilePath $exe -PassThru
Start-Sleep -Seconds 3
$probe = Start-Process -FilePath 'pwsh' -ArgumentList "-NoProfile -STA -File `"$ws\probe.ps1`" -LogFile `"$replayLog`" -X 300 -Y 260" -PassThru
Start-Sleep -Seconds 3

$appWin = Get-MkaWindow -ProcessId $app.Id
if ($appWin -eq [IntPtr]::Zero) { Write-Output "RESULT|$Tag|NO_APP"; exit 1 }
$probeWin = Get-MkaWindow -ProcessId $probe.Id
if ($probeWin -eq [IntPtr]::Zero) { Write-Output "RESULT|$Tag|NO_PROBE"; exit 1 }

# 切入“键鼠录制”页并打开文件
Set-MkaForeground $appWin
Start-Sleep -Milliseconds 400
Invoke-MkaClickClient -Handle $appWin -Fx 0.581 -Fy 0.114 | Out-Null
Start-Sleep -Milliseconds 400
if (-not $SkipOpen) {
    Invoke-MkaClickClient -Handle $appWin -Fx 0.102 -Fy 0.192 | Out-Null
    Start-Sleep -Seconds 3
    Set-Clipboard -Value $MkaPath
    Add-Type -AssemblyName System.Windows.Forms
    [System.Windows.Forms.SendKeys]::SendWait('^v')
    Start-Sleep -Milliseconds 400
    [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
    Start-Sleep -Seconds 2
}

# 选择目标窗口：点“选择窗口”后立刻把对照窗口切到前台，倒计时结束时取到的就是它
Invoke-MkaClickClient -Handle $appWin -Fx 0.917 -Fy 0.262 | Out-Null
Start-Sleep -Milliseconds 250
Set-MkaForeground $probeWin
Start-Sleep -Milliseconds 3600

# 播放前清空对照日志：只统计回放期间的事件（排除选择窗口等界面点击）
Set-Content -Path $replayLog -Value 'kind|detail|x|y|ms' -Encoding utf8
# 播放：目标窗口在前台，按 F9
Set-MkaForeground $probeWin
Start-Sleep -Milliseconds 300
Invoke-MkaKey -VirtualKey 0x78 -HoldMs 60
$started = Get-Date
$deadline = $started.AddSeconds($TimeoutSec)
$expectUs = 6999650
$scaledSec = 0
if ($Infinite -ne 0) { $scaledSec = 0 } else { $scaledSec = ($expectUs / 1e6) * ($SpeedQ / $SpeedP) * $Count }
Start-Sleep -Milliseconds 500

if ($scaledSec -gt 0) {
    $wait = [Math]::Min($TimeoutSec, [Math]::Ceiling($scaledSec) + 2)
    Start-Sleep -Seconds $wait
} else {
    Start-Sleep -Seconds ([Math]::Min($TimeoutSec, 6))
}
# 只有无限循环才需要主动停止；有限次播完后再按一次会误触发第二轮
if ($Infinite -ne 0) {
    Invoke-MkaKey -VirtualKey 0x78 -HoldMs 60
    Start-Sleep -Seconds 1
}
$elapsed = ((Get-Date) - $started).TotalSeconds

Save-MkaScreenshot -Handle $appWin -OutFile (Join-Path $ws "shot-play-$Tag.png") | Out-Null
Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

# 统计对照窗口收到的事件
$rows = @()
if (Test-Path $replayLog) {
    $rows = Get-Content $replayLog | Select-Object -Skip 1 | ForEach-Object {
        $p = $_ -split '\|'
        [pscustomobject]@{ kind = $p[0]; detail = $p[1]; ms = [int]$p[4] }
    }
}
$downs = ($rows | Where-Object { $_.kind -eq 'button_down' }).Count
$ups = ($rows | Where-Object { $_.kind -eq 'button_up' }).Count
$wheels = ($rows | Where-Object { $_.kind -eq 'wheel' }).Count
$keysDown = ($rows | Where-Object { $_.kind -eq 'key_down' }).Count
$keysUp = ($rows | Where-Object { $_.kind -eq 'key_up' }).Count
$spanMs = 0
if ($rows.Count -gt 0) { $spanMs = ($rows | Measure-Object -Property ms -Maximum).Maximum }
Write-Output ("RESULT|{0}|downs={1};ups={2};wheels={3};keydowns={4};keyups={5};span_ms={6};wall_s={7:N2}" -f $Tag, $downs, $ups, $wheels, $keysDown, $keysUp, $spanMs, $elapsed)
