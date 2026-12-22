# Generates assets/icon.ico for desktop-app.
# Design mirrors make_tray_icon() in src/main.rs: four rounded tiles in a
# 2x2 grid on a 32-unit canvas, colors from win::TILE_COLORS.
# ASCII only. Requires System.Drawing (Windows PowerShell / pwsh on Windows).
param([string]$OutPath = "")

Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrEmpty($OutPath)) {
    $OutPath = Join-Path $root "assets\icon.ico"
}
$outDir = Split-Path -Parent $OutPath
if (-not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Path $outDir | Out-Null
}

$grid = 32.0
# Same tiles and order as make_tray_icon(): (4,4)=c[0], (18,4)=c[1], (4,18)=c[3], (18,18)=c[4].
$tiles = @(
    @{ X = 4.0;  Y = 4.0;  Color = 0x0A84FF },
    @{ X = 18.0; Y = 4.0;  Color = 0x30D158 },
    @{ X = 4.0;  Y = 18.0; Color = 0xFF375F },
    @{ X = 18.0; Y = 18.0; Color = 0xBF5AF2 }
)
$tileSize = 10.0
$tileRadius = 3.0

function New-RoundedPath([System.Drawing.RectangleF]$r, [float]$rad) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $rad * 2.0
    $p.AddArc($r.X, $r.Y, $d, $d, 180, 90)
    $p.AddArc($r.Right - $d, $r.Y, $d, $d, 270, 90)
    $p.AddArc($r.Right - $d, $r.Bottom - $d, $d, $d, 0, 90)
    $p.AddArc($r.X, $r.Bottom - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

$sizes = @(16, 32, 48, 256)
$images = New-Object System.Collections.ArrayList

foreach ($sz in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap($sz, $sz, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try {
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.Clear([System.Drawing.Color]::Transparent)
            $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
            $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
            $scale = [float]$sz / [float]$grid
            foreach ($t in $tiles) {
                $rc = New-Object System.Drawing.RectangleF(
                    [float]($t.X * $scale),
                    [float]($t.Y * $scale),
                    [float]($tileSize * $scale),
                    [float]($tileSize * $scale))
                $path = New-RoundedPath $rc ([float]($tileRadius * $scale))
                $brush = $null
                try {
                    $rgb = [int]$t.Color
                    $col = [System.Drawing.Color]::FromArgb(
                        255,
                        ($rgb -shr 16) -band 255,
                        ($rgb -shr 8) -band 255,
                        $rgb -band 255)
                    $brush = New-Object System.Drawing.SolidBrush($col)
                    $g.FillPath($brush, $path)
                } finally {
                    if ($null -ne $brush) { $brush.Dispose() }
                    $path.Dispose()
                }
            }
        } finally {
            $g.Dispose()
        }
        $ms = New-Object System.IO.MemoryStream
        try {
            $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
            [void]$images.Add(@{ Size = $sz; Bytes = $ms.ToArray() })
        } finally {
            $ms.Dispose()
        }
    } finally {
        $bmp.Dispose()
    }
}

# ICO container: ICONDIR (6 bytes) + ICONDIRENTRY (16 bytes each) + PNG payloads.
$fs = [System.IO.File]::Create($OutPath)
$bw = New-Object System.IO.BinaryWriter($fs)
try {
    $bw.Write([uint16]0)
    $bw.Write([uint16]1)
    $bw.Write([uint16]$images.Count)
    $offset = 6 + 16 * $images.Count
    foreach ($img in $images) {
        $sz = [int]$img.Size
        $bytes = [byte[]]$img.Bytes
        $dim = if ($sz -ge 256) { 0 } else { $sz }
        $bw.Write([byte]$dim)
        $bw.Write([byte]$dim)
        $bw.Write([byte]0)
        $bw.Write([byte]0)
        $bw.Write([uint16]1)
        $bw.Write([uint16]32)
        $bw.Write([uint32]$bytes.Length)
        $bw.Write([uint32]$offset)
        $offset += $bytes.Length
    }
    foreach ($img in $images) {
        $bw.Write([byte[]]$img.Bytes)
    }
} finally {
    $bw.Dispose()
    $fs.Dispose()
}

$len = (Get-Item $OutPath).Length
Write-Output ("icon written: " + $OutPath + " (" + $len + " bytes)")
