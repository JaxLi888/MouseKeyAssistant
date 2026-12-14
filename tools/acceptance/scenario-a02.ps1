# A02 连点精度：高效(100ms)/极速(10ms) 各 60 秒 × 3 轮，由对照窗口实际计数
param([int]$Seconds = 60, [int]$Rounds = 3)
$ErrorActionPreference = 'Stop'
$ws = $PSScriptRoot
$exe = if ($env:MKA_APP_EXE) { $env:MKA_APP_EXE } else { (Join-Path $PSScriptRoot '..\..\dist\test\MouseKeyAssistant-test.exe') }
. (Join-Path $ws 'mka-auto.ps1')
$log = Join-Path $ws 'debug-a02.log'
Remove-Item $log -ErrorAction SilentlyContinue
$env:MKA_DEBUG_LOG = $log
$env:MKA_SKIP_TARGET_CHECK = '1'

$cfgDir = Join-Path $env:LOCALAPPDATA 'MouseKeyAssistant'
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null

$cases = @(
    @{ Name = 'efficient-100ms'; Mode = 0; Interval = 100; Theory = 10.0 },
    @{ Name = 'turbo-10ms'; Mode = 1; Interval = 10; Theory = 100.0 }
)

foreach ($case in $cases) {
    for ($round = 1; $round -le $Rounds; $round++) {
        Get-Process MouseKeyAssistant -ErrorAction SilentlyContinue | ForEach-Object { Stop-Process -Id $_.Id -Force }
        Start-Sleep -Milliseconds 800
        if (-not (Test-MkaHotkeysFree)) { Write-Output "RESULT|$($case.Name)|round=$round|HOTKEYS_BUSY"; continue }

        @{
            version = 1; click_button = 0; click_mode = $case.Mode; custom_interval_ms = $case.Interval
            hotkeys = @{
                clicker = @{ vk = 117; modifiers = 0 }; record = @{ vk = 119; modifiers = 0 }
                playback = @{ vk = 120; modifiers = 0 }; emergency = @{ vk = 122; modifiers = 3 }
            }
            speed_p = 1; speed_q = 1; loop_enabled = $false; play_count = 1; infinite = $false
        } | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $cfgDir 'settings.json') -Encoding utf8

        $probeLog = Join-Path $ws ("a02-{0}-{1}.csv" -f $case.Name, $round)
        Remove-Item $probeLog -ErrorAction SilentlyContinue
        $app = Start-Process -FilePath $exe -PassThru
        Start-Sleep -Seconds 3
        $probe = Start-Process -FilePath 'pwsh' -ArgumentList "-NoProfile -STA -File `"$ws\probe.ps1`" -LogFile `"$probeLog`" -X 300 -Y 260" -PassThru
        Start-Sleep -Seconds 3
        $probeWin = Get-MkaWindow -ProcessId $probe.Id
        if ($probeWin -eq [IntPtr]::Zero) { Write-Output "RESULT|$($case.Name)|round=$round|NO_PROBE"; continue }
        Set-MkaForeground $probeWin | Out-Null
        # 指针放到对照窗口中央，避免点到本程序窗口
        $c = Get-MkaClientRect $probeWin
        Invoke-MkaMove ([int]($c.Left + $c.Width / 2)) ([int]($c.Top + $c.Height / 2))
        Start-Sleep -Milliseconds 300

        $sw = [Diagnostics.Stopwatch]::StartNew()
        Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50     # F6 开始
        Start-Sleep -Seconds $Seconds
        Invoke-MkaKey -VirtualKey 0x75 -HoldMs 50     # F6 停止
        $sw.Stop()
        Start-Sleep -Milliseconds 800

        $clicks = 0
        if (Test-Path $probeLog) {
            $clicks = (Get-Content $probeLog | Select-Object -Skip 1 | Where-Object { $_ -match '^button_down' }).Count
        }
        $expected = [Math]::Round($case.Theory * $sw.Elapsed.TotalSeconds)
        $errorPct = 0
        if ($expected -gt 0) { $errorPct = ($clicks - $expected) / $expected * 100 }
        Write-Output ("RESULT|{0}|round={1}|seconds={2:N2}|expected={3}|received={4}|error_pct={5:N2}" -f $case.Name, $round, $sw.Elapsed.TotalSeconds, $expected, $clicks, $errorPct)

        Stop-Process -Id $probe.Id -Force -ErrorAction SilentlyContinue
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
    }
}
"=== 程序自报 ==="
Get-Content $log | Select-String -Pattern "连点结束" | ForEach-Object { $_.Line }
