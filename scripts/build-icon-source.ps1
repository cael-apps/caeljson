[CmdletBinding()]
param(
    [string]$OutPath = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

if ([string]::IsNullOrWhiteSpace($OutPath)) {
    $OutPath = Join-Path $PSScriptRoot "..\assets\icon-source.png"
}

$outDir = Split-Path -Parent $OutPath
if (-not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}

function New-RoundedRectPath {
    param(
        [float]$X,
        [float]$Y,
        [float]$Width,
        [float]$Height,
        [float]$Radius
    )
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $Radius * 2.0
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $Width - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $Width - $d, $Y + $Height - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $Height - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function New-LeftBracePath {
    param(
        [float]$Dx = 0.0,
        [float]$Dy = 0.0
    )
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    # Crisp geometric '{' (~76px uniform thickness, symmetric around y=512)
    # Outer top arm -> top-left curve -> upper vertical stem
    $p.AddLine(452 + $Dx, 232 + $Dy, 344 + $Dx, 232 + $Dy)
    $p.AddBezier(
        [System.Drawing.PointF]::new(344 + $Dx, 232 + $Dy),
        [System.Drawing.PointF]::new(270 + $Dx, 232 + $Dy),
        [System.Drawing.PointF]::new(270 + $Dx, 232 + $Dy),
        [System.Drawing.PointF]::new(270 + $Dx, 306 + $Dy)
    )
    $p.AddLine(270 + $Dx, 306 + $Dy, 270 + $Dx, 424 + $Dy)
    # Outer middle cusp (45-deg bevels + flat nose)
    $p.AddLine(270 + $Dx, 424 + $Dy, 192 + $Dx, 502 + $Dy)
    $p.AddLine(192 + $Dx, 502 + $Dy, 192 + $Dx, 522 + $Dy)
    $p.AddLine(192 + $Dx, 522 + $Dy, 270 + $Dx, 600 + $Dy)
    # Outer lower vertical stem -> bottom-left curve -> bottom arm
    $p.AddLine(270 + $Dx, 600 + $Dy, 270 + $Dx, 718 + $Dy)
    $p.AddBezier(
        [System.Drawing.PointF]::new(270 + $Dx, 718 + $Dy),
        [System.Drawing.PointF]::new(270 + $Dx, 792 + $Dy),
        [System.Drawing.PointF]::new(270 + $Dx, 792 + $Dy),
        [System.Drawing.PointF]::new(344 + $Dx, 792 + $Dy)
    )
    $p.AddLine(344 + $Dx, 792 + $Dy, 452 + $Dx, 792 + $Dy)
    # Bottom arm end -> inner bottom-left curve -> inner lower stem
    $p.AddLine(452 + $Dx, 792 + $Dy, 452 + $Dx, 716 + $Dy)
    $p.AddLine(452 + $Dx, 716 + $Dy, 366 + $Dx, 716 + $Dy)
    $p.AddBezier(
        [System.Drawing.PointF]::new(366 + $Dx, 716 + $Dy),
        [System.Drawing.PointF]::new(348 + $Dx, 716 + $Dy),
        [System.Drawing.PointF]::new(348 + $Dx, 716 + $Dy),
        [System.Drawing.PointF]::new(348 + $Dx, 698 + $Dy)
    )
    $p.AddLine(348 + $Dx, 698 + $Dy, 348 + $Dx, 570 + $Dy)
    # Inner middle notch
    $p.AddLine(348 + $Dx, 570 + $Dy, 290 + $Dx, 512 + $Dy)
    $p.AddLine(290 + $Dx, 512 + $Dy, 348 + $Dx, 454 + $Dy)
    # Inner upper stem -> inner top-left curve -> inner top arm
    $p.AddLine(348 + $Dx, 454 + $Dy, 348 + $Dx, 326 + $Dy)
    $p.AddBezier(
        [System.Drawing.PointF]::new(348 + $Dx, 326 + $Dy),
        [System.Drawing.PointF]::new(348 + $Dx, 308 + $Dy),
        [System.Drawing.PointF]::new(348 + $Dx, 308 + $Dy),
        [System.Drawing.PointF]::new(366 + $Dx, 308 + $Dy)
    )
    $p.AddLine(366 + $Dx, 308 + $Dy, 452 + $Dx, 308 + $Dy)
    $p.CloseFigure()
    return $p
}

$size = 1024
$bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($bmp)
try {
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # Rounded squircle (~22% corner radius)
    $margin = 28.0
    $sqSize = $size - ($margin * 2.0) # 968
    $radius = [Math]::Round($sqSize * 0.22) # ~213px (~22% radius)

    $outerPath = New-RoundedRectPath -X $margin -Y $margin -Width $sqSize -Height $sqSize -Radius $radius
    $bgRect = New-Object System.Drawing.RectangleF($margin, $margin, $sqSize, $sqSize)
    $bgBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $bgRect,
        [System.Drawing.Color]::FromArgb(255, 0x14, 0x17, 0x1C),
        [System.Drawing.Color]::FromArgb(255, 0x1C, 0x21, 0x28),
        [System.Drawing.Drawing2D.LinearGradientMode]::ForwardDiagonal
    )
    try {
        $g.FillPath($bgBrush, $outerPath)
    } finally {
        $bgBrush.Dispose()
    }

    # Neutral metallic inner rim (#4B5563 -> #2B313A)
    $rimInset = 10.0
    $rimPath = New-RoundedRectPath -X ($margin + $rimInset) -Y ($margin + $rimInset) -Width ($sqSize - 2.0 * $rimInset) -Height ($sqSize - 2.0 * $rimInset) -Radius ($radius - $rimInset)
    $rimBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $bgRect,
        [System.Drawing.Color]::FromArgb(255, 0x4B, 0x55, 0x63),
        [System.Drawing.Color]::FromArgb(255, 0x2B, 0x31, 0x3A),
        [System.Drawing.Drawing2D.LinearGradientMode]::ForwardDiagonal
    )
    $rimPen = New-Object System.Drawing.Pen($rimBrush, 16.0)
    try {
        $g.DrawPath($rimPen, $rimPath)
    } finally {
        $rimPen.Dispose()
        $rimBrush.Dispose()
        $rimPath.Dispose()
    }

    # Subtle outer dark crisp hairline
    $edgePen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(180, 0x0B, 0x0D, 0x10), 4.0)
    try {
        $g.DrawPath($edgePen, $outerPath)
    } finally {
        $edgePen.Dispose()
        $outerPath.Dispose()
    }

    # Build '{' and mirrored '}' paths
    $leftBrace = New-LeftBracePath
    $rightBrace = New-LeftBracePath
    $mirrorMatrix = New-Object System.Drawing.Drawing2D.Matrix(-1.0, 0.0, 0.0, 1.0, [float]$size, 0.0)
    $rightBrace.Transform($mirrorMatrix)
    $mirrorMatrix.Dispose()

    # Soft drop shadow under braces for depth
    $shadowLeft = New-LeftBracePath -Dx 0.0 -Dy 10.0
    $shadowRight = New-LeftBracePath -Dx 0.0 -Dy 10.0
    $shadowMirror = New-Object System.Drawing.Drawing2D.Matrix(-1.0, 0.0, 0.0, 1.0, [float]$size, 0.0)
    $shadowRight.Transform($shadowMirror)
    $shadowMirror.Dispose()
    $shadowBrush = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::FromArgb(110, 0, 0, 0))
    try {
        $g.FillPath($shadowBrush, $shadowLeft)
        $g.FillPath($shadowBrush, $shadowRight)
    } finally {
        $shadowBrush.Dispose()
        $shadowLeft.Dispose()
        $shadowRight.Dispose()
    }

    # Amber Gold gradient (#FBBF24 -> #F59E0B)
    $glyphRect = New-Object System.Drawing.RectangleF(180.0, 224.0, 664.0, 576.0)
    $goldBrush = New-Object System.Drawing.Drawing2D.LinearGradientBrush(
        $glyphRect,
        [System.Drawing.Color]::FromArgb(255, 0xFB, 0xBF, 0x24),
        [System.Drawing.Color]::FromArgb(255, 0xF5, 0x9E, 0x0B),
        [System.Drawing.Drawing2D.LinearGradientMode]::Vertical
    )
    $rimGlyphPen = New-Object System.Drawing.Pen([System.Drawing.Color]::FromArgb(90, 0xFD, 0xE6, 0x8A), 3.0)
    try {
        $g.FillPath($goldBrush, $leftBrace)
        $g.FillPath($goldBrush, $rightBrace)
        $g.DrawPath($rimGlyphPen, $leftBrace)
        $g.DrawPath($rimGlyphPen, $rightBrace)
    } finally {
        $rimGlyphPen.Dispose()
        $goldBrush.Dispose()
        $leftBrace.Dispose()
        $rightBrace.Dispose()
    }

    $resolvedOut = [System.IO.Path]::GetFullPath($OutPath)
    $bmp.Save($resolvedOut, [System.Drawing.Imaging.ImageFormat]::Png)
    Write-Output "Generated $resolvedOut (${size}x${size})"
} finally {
    $g.Dispose()
    $bmp.Dispose()
}
