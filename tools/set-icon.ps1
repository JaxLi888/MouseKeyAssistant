param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Ico = "$PSScriptRoot/../assets/app.ico"
)

# 把 .ico 写入目标 EXE 的资源（RT_ICON + RT_GROUP_ICON），不依赖额外工具或依赖包。

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class IconRes {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr BeginUpdateResource(string fileName, bool deleteExistingResources);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool UpdateResource(IntPtr hUpdate, IntPtr lpType, IntPtr lpName, ushort wLanguage, byte[] lpData, uint cbData);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool EndUpdateResource(IntPtr hUpdate, bool discard);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr LoadLibraryEx(string fileName, IntPtr file, uint flags);

    [DllImport("kernel32.dll")]
    public static extern bool FreeLibrary(IntPtr module);

    public delegate bool EnumResNameProc(IntPtr hModule, IntPtr lpszType, IntPtr lpszName, IntPtr lParam);

    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool EnumResourceNames(IntPtr hModule, IntPtr lpszType, EnumResNameProc callback, IntPtr lParam);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern IntPtr LoadImage(IntPtr hInst, IntPtr name, uint type, int cx, int cy, uint fuLoad);
}
'@

function Get-IconEntries([string]$path) {
    $bytes = [System.IO.File]::ReadAllBytes($path)
    if ($bytes.Length -lt 6) { throw "不是有效的 ico：$path" }
    $count = [BitConverter]::ToUInt16($bytes, 4)
    $entries = @()
    for ($i = 0; $i -lt $count; $i++) {
        $off = 6 + 16 * $i
        $w = $bytes[$off]
        $h = $bytes[$off + 1]
        $bpp = [BitConverter]::ToUInt16($bytes, $off + 6)
        $len = [BitConverter]::ToUInt32($bytes, $off + 8)
        $dataOff = [BitConverter]::ToUInt32($bytes, $off + 12)
        $data = New-Object byte[] $len
        [Array]::Copy($bytes, $dataOff, $data, 0, $len)
        $entries += [pscustomobject]@{ Width = $w; Height = $h; Bpp = $bpp; Data = $data }
    }
    return $entries
}

$entries = Get-IconEntries $Ico
if ($entries.Count -eq 0) { throw "ico 中没有图像：$Ico" }

$RT_ICON = [IntPtr]3
$RT_GROUP_ICON = [IntPtr]14

# 1) 先枚举现有图标组，逐个删除（避免旧图标残留占用显示）
$existingGroups = @()
$hMod = [IconRes]::LoadLibraryEx($Exe, [IntPtr]::Zero, 0x00000002)
if ($hMod -ne [IntPtr]::Zero) {
    $cb = [IconRes+EnumResNameProc]{
        param($m, $t, $n, $l)
        if ([Int64]$n -lt 0x10000) { $script:existingGroups += [int]$n }
        return $true
    }
    [IconRes]::EnumResourceNames($hMod, $RT_GROUP_ICON, $cb, [IntPtr]::Zero) | Out-Null
    [IconRes]::FreeLibrary($hMod) | Out-Null
}

$h = [IconRes]::BeginUpdateResource($Exe, $false)
if ($h -eq [IntPtr]::Zero) { throw "无法打开 EXE 进行资源更新：$Exe（错误 $([Runtime.InteropServices.Marshal]::GetLastWin32Error())）" }

try {
    foreach ($gid in $existingGroups) {
        [IconRes]::UpdateResource($h, $RT_GROUP_ICON, [IntPtr]$gid, 0, $null, 0) | Out-Null
    }
    # 2) 写入每个尺寸的 RT_ICON，ID 从 1 开始
    for ($i = 0; $i -lt $entries.Count; $i++) {
        $id = $i + 1
        $ok = [IconRes]::UpdateResource($h, $RT_ICON, [IntPtr]$id, 0, $entries[$i].Data, $entries[$i].Data.Length)
        if (-not $ok) { throw "写入 RT_ICON 失败：$([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
    }
    # 3) 构造 RT_GROUP_ICON（GRPICONDIR + GRPICONDIRENTRY）
    $ms = New-Object System.IO.MemoryStream
    $bw = New-Object System.IO.BinaryWriter($ms)
    $bw.Write([UInt16]0)
    $bw.Write([UInt16]1)
    $bw.Write([UInt16]$entries.Count)
    for ($i = 0; $i -lt $entries.Count; $i++) {
        $e = $entries[$i]
        $bw.Write([Byte]$e.Width)
        $bw.Write([Byte]$e.Height)
        $bw.Write([Byte]0)
        $bw.Write([Byte]0)
        $bw.Write([UInt16]1)
        $bw.Write([UInt16]$e.Bpp)
        $bw.Write([UInt32]$e.Data.Length)
        $bw.Write([UInt16]($i + 1))
    }
    $bw.Flush()
    $group = $ms.ToArray()
    $bw.Dispose(); $ms.Dispose()

    $ok = [IconRes]::UpdateResource($h, $RT_GROUP_ICON, [IntPtr]1, 0, $group, $group.Length)
    if (-not $ok) { throw "写入 RT_GROUP_ICON 失败：$([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }

    [IconRes]::EndUpdateResource($h, $false) | Out-Null
}
catch {
    [IconRes]::EndUpdateResource($h, $true) | Out-Null
    throw
}

"icon applied: $Exe  ($($entries.Count) sizes: $(($entries | ForEach-Object { "$($_.Width)" }) -join ','))"
