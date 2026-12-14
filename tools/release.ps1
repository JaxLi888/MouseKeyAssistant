# 键鼠精灵 · Windows x64 发布脚本
# 用法（在仓库根执行）：pwsh -NoProfile -File ./tools/release.ps1
#
# 流程：检查工具链 → 格式化/静态检查（可选）→ 构建播放器 → 以模板为构建输入构建主程序
#      → 复制到 dist → 用正式主程序的导出路径生成示例播放器 → 记录产物 SHA-256。
# 模板缺失时主程序构建会直接失败（MKA_PLAYER_TEMPLATE_REQUIRED=1），不会产出“不能编译”的假成品。

[CmdletBinding()]
param(
    [string]$Target = 'x86_64-pc-windows-msvc',
    [string]$Configuration = 'release',
    [switch]$SkipChecks,
    [switch]$SkipTests
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    function Step($name) { Write-Host "`n=== $name ===" -ForegroundColor Cyan }

    Step '1/8 工具链'
    $rustc = Get-Command rustc -ErrorAction SilentlyContinue
    if (-not $rustc) {
        throw '找不到 rustc：请把 Rust 工具链 bin 目录加入 PATH（本机为 D:\tools\rust-1.100.1\bin）'
    }
    rustc -Vv
    cargo -V
    Write-Host "目标：$Target / $Configuration"

    if (-not $SkipChecks) {
        Step '2/8 cargo fmt --check'
        cargo fmt --all -- --check
        if ($LASTEXITCODE -ne 0) { throw 'cargo fmt 检查未通过' }

        Step '3/8 cargo clippy -D warnings'
        cargo clippy --workspace --all-targets --target $Target -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw 'clippy 未通过' }
    }

    if (-not $SkipTests) {
        Step '4/8 cargo test'
        cargo test --workspace --target $Target
        if ($LASTEXITCODE -ne 0) { throw '测试未通过' }
    }

    Step '5/8 构建播放器（固定模板）'
    # 播放器构建时不设置模板变量，避免任何递归嵌入。
    Remove-Item Env:MKA_PLAYER_TEMPLATE -ErrorAction SilentlyContinue
    Remove-Item Env:MKA_PLAYER_TEMPLATE_REQUIRED -ErrorAction SilentlyContinue
    cargo build -p mka-player --$Configuration --target $Target --locked
    if ($LASTEXITCODE -ne 0) { throw '播放器构建失败' }

    $playerExe = Join-Path $root "target\$Target\$Configuration\mka-player.exe"
    if (-not (Test-Path $playerExe)) { throw "找不到播放器产物：$playerExe" }
    # 给播放器模板写入应用图标：导出出去的独立 EXE 会带着这个图标
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'set-icon.ps1') -Exe $playerExe
    if ($LASTEXITCODE -ne 0) { throw '播放器模板写入图标失败' }
    $playerSize = (Get-Item $playerExe).Length
    Write-Host ("播放器模板：{0}（{1:N0} 字节）" -f $playerExe, $playerSize)

    Step '6/8 以模板为构建输入构建主程序'
    $env:MKA_PLAYER_TEMPLATE = $playerExe
    $env:MKA_PLAYER_TEMPLATE_REQUIRED = '1'
    cargo build -p mka-app --$Configuration --target $Target --locked
    if ($LASTEXITCODE -ne 0) { throw '主程序构建失败（模板缺失或构建错误）' }

    Step '7/8 生成 dist'
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    $appExe = Join-Path $root "target\$Target\$Configuration\mka-app.exe"
    $distApp = Join-Path $dist 'MouseKeyAssistant.exe'
    Copy-Item $appExe $distApp -Force
    # 主程序同样写入图标
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'set-icon.ps1') -Exe $distApp
    if ($LASTEXITCODE -ne 0) { throw '主程序写入图标失败' }
    Copy-Item (Join-Path $root 'fixtures\左键测试.mka') (Join-Path $dist '示例.mka') -Force

    Step '8/8 用正式主程序导出示例播放器'
    $distPlayer = Join-Path $dist '示例播放器.exe'
    if (Test-Path $distPlayer) { Remove-Item $distPlayer -Force }
    # 主程序是 GUI 子系统，PowerShell 不会自动等待，必须用 -Wait 并检查退出码
    # 路径可能含空格，必须整体加引号传给进程
    $exportArgs = '--export "{0}" "{1}" --speed 2/1 --count 3' -f (Join-Path $dist '示例.mka'), $distPlayer
    $proc = Start-Process -FilePath $distApp -Wait -PassThru -ArgumentList $exportArgs
    if ($proc.ExitCode -ne 0) { throw "示例播放器导出失败（退出码 $($proc.ExitCode)）" }
    if (-not (Test-Path $distPlayer)) { throw '示例播放器没有生成' }

    Write-Host '回读校验导出的播放器数据…'
    $proc = Start-Process -FilePath $distApp -Wait -PassThru -ArgumentList ('--inspect "{0}"' -f $distPlayer)
    if ($proc.ExitCode -ne 0) { throw '导出的播放器数据回读校验失败' }

    Write-Host "`n=== 产物清单（SHA-256）===" -ForegroundColor Green
    Get-ChildItem $dist -File |
        Sort-Object Name |
        ForEach-Object {
            $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
            [pscustomobject]@{
                文件  = $_.Name
                字节  = $_.Length
                SHA256 = $hash
            }
        } | Format-Table -AutoSize

    Write-Host '提示：导出的 EXE 会因写入资源而改变数字签名状态；如需签名请在生成后再签。' -ForegroundColor Yellow
    Write-Host '下一步：在干净 Windows 10/11 x64 上按 README 的 A09 步骤实测。' -ForegroundColor Yellow
}
finally {
    Remove-Item Env:MKA_PLAYER_TEMPLATE -ErrorAction SilentlyContinue
    Remove-Item Env:MKA_PLAYER_TEMPLATE_REQUIRED -ErrorAction SilentlyContinue
    Pop-Location
}
