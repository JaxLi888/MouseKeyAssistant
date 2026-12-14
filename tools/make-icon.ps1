param([string]$Out = "$PSScriptRoot/../assets/app.ico")

# 生成应用图标：绿色圆角底 + 白色鼠标 + 白色键盘（键位镂空）
Add-Type -AssemblyName System.Drawing

function New-RoundedRect([double]$x, [double]$y, [double]$w, [double]$h, [double]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    if ($r -lt 0.5) { $r = 0.5 }
    if ($r * 2 -gt $w) { $r = $w / 2 }
    if ($r * 2 -gt $h) { $r = $h / 2 }
    $d = 2 * $r
    $p.AddArc([single]$x, [single]$y, [single]$d, [single]$d, 180, 90)
    $p.AddArc([single]($x + $w - $d), [single]$y, [single]$d, [single]$d, 270, 90)
    $p.AddArc([single]($x + $w - $d), [single]($y + $h - $d), [single]$d, [single]$d, 0, 90)
    $p.AddArc([single]$x, [single]($y + $h - $d), [single]$d, [single]$d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-IconBitmap([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap($size, $size)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.Clear([System.Drawing.Color]::Transparent)

    $green = [System.Drawing.Color]::FromArgb(255, 0x2E, 0x7D, 0x32)
    $white = [System.Drawing.Color]::White

    $gb = New-Object System.Drawing.SolidBrush($green)
    $wb = New-Object System.Drawing.SolidBrush($white)

    $bg = New-RoundedRect 0 0 $size $size ($size * 0.19)
    $g.FillPath($gb, $bg)

    # 鼠标：白色描边圆角竖矩形 + 中缝
    $mw = $size * 0.28
    $mh = $size * 0.50
    $mx = $size * 0.14
    $my = $size * 0.22
    $mp = New-RoundedRect $mx $my $mw $mh ($mw * 0.46)
    $pen = New-Object System.Drawing.Pen($white, [float][Math]::Max(1.0, $size * 0.058))
    $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
    $g.DrawPath($pen, $mp)
    $g.DrawLine($pen, [single]($mx + $mw / 2), [single]($my + $size * 0.035), [single]($mx + $mw / 2), [single]($my + $size * 0.185))

    # 键盘：白色实心圆角矩形 + 绿色键位
    $kw = $size * 0.44
    $kh = $size * 0.36
    $kx = $size * 0.50
    $ky = $size * 0.42
    $kp = New-RoundedRect $kx $ky $kw $kh ($size * 0.06)
    $g.FillPath($wb, $kp)

    $keyW = $kw * 0.20
    $keyH = $kh * 0.22
    $gapX = ($kw - 3 * $keyW) / 4
    $gapY = ($kh - 2 * $keyH) / 3
    for ($row = 0; $row -lt 2; $row++) {
        for ($col = 0; $col -lt 3; $col++) {
            $px = $kx + $gapX + $col * ($keyW + $gapX)
            $py = $ky + $gapY + $row * ($keyH + $gapY)
            $r = [Math]::Max(0.5, $size * 0.010)
            $pth = New-RoundedRect $px $py $keyW $keyH $r
            $g.FillPath($gb, $pth)
            $pth.Dispose()
        }
    }

    $pen.Dispose(); $gb.Dispose(); $wb.Dispose(); $bg.Dispose(); $mp.Dispose(); $kp.Dispose()
    $g.Dispose()
    return $bmp
}

$sizes = @(16, 24, 32, 48, 64, 128, 256)
$pngs = @()
foreach ($s in $sizes) {
    $bmp = New-IconBitmap $s
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $pngs += ,@($s, $ms.ToArray())
    $ms.Dispose(); $bmp.Dispose()
}

$dir = Split-Path -Parent $Out
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }

$fs = [System.IO.File]::Create($Out)
$bw = New-Object System.IO.BinaryWriter($fs)
$bw.Write([UInt16]0)
$bw.Write([UInt16]1)
$bw.Write([UInt16]$pngs.Count)
$offset = 6 + 16 * $pngs.Count
foreach ($p in $pngs) {
    $s = $p[0]
    $data = $p[1]
    $wh = [Byte]$(if ($s -ge 256) { 0 } else { $s })
    $bw.Write($wh)
    $bw.Write($wh)
    $bw.Write([Byte]0)
    $bw.Write([Byte]0)
    $bw.Write([UInt16]1)
    $bw.Write([UInt16]32)
    $bw.Write([UInt32]$data.Length)
    $bw.Write([UInt32]$offset)
    $offset += $data.Length
}
foreach ($p in $pngs) { $bw.Write($p[1]) }
$bw.Flush(); $bw.Close(); $fs.Close()

# 同时导出一张 256×256 PNG：Slint 窗口图标（标题栏 / 任务栏）用
$pngOut = Join-Path $dir 'icon-256.png'
$big = New-IconBitmap 256
$big.Save($pngOut, [System.Drawing.Imaging.ImageFormat]::Png)
$big.Dispose()

"icon written: $Out ($((Get-Item $Out).Length) bytes); png: $pngOut"
