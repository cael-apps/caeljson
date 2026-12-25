[CmdletBinding()]
param(
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = [System.IO.Path]::Combine($PSScriptRoot, "..", "fixtures", "generated")
}

$hostileDir = Join-Path $OutDir "hostile"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path $hostileDir | Out-Null

$resolvedOut = (Resolve-Path $OutDir).Path
$resolvedHostile = (Resolve-Path $hostileDir).Path

$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$utf8Bom = New-Object System.Text.UTF8Encoding($true)

# Deterministic PRNG (zero PII)
$rng = New-Object System.Random(20260401)
$services = @("ingest", "parser", "index", "cache", "metrics", "export", "query", "router")
$levels = @("debug", "info", "warn", "error")
$regions = @("us-east", "us-west", "eu-central", "ap-south")
$tags = @("alpha", "beta", "canary", "batch", "stream", "compact", "verified", "synthetic")

# 1. large-50mb.json (>= 52,428,800 bytes, valid JSON)
$largePath = Join-Path $resolvedOut "large-50mb.json"
$targetBytes = 52428800L
$sw = New-Object System.IO.StreamWriter($largePath, $false, $utf8NoBom, 65536)
try {
    $sw.NewLine = "`n"
    $sw.Write('{"schema":"caeljson.synthetic.dataset.v1","seed":20260401,"records":[')
    $sb = New-Object System.Text.StringBuilder(32768)
    $i = 0
    while ($true) {
        $svc = $services[$rng.Next($services.Length)]
        $lvl = $levels[$rng.Next($levels.Length)]
        $reg = $regions[$rng.Next($regions.Length)]
        $t1 = $tags[$rng.Next($tags.Length)]
        $t2 = $tags[$rng.Next($tags.Length)]
        $lat = $rng.Next(1, 2500)
        $bytes = $rng.Next(64, 65536)
        $ok = if (($i % 19) -eq 0) { "false" } else { "true" }
        $sec = $i % 60
        $min = [int]($i / 60) % 60
        $hr = [int]($i / 3600) % 24
        $ts = "2026-01-15T{0:D2}:{1:D2}:{2:D2}Z" -f $hr, $min, $sec

        if ($i -gt 0) {
            [void]$sb.Append(',')
        }
        [void]$sb.Append('{"id":').Append($i)
        [void]$sb.Append(',"ts":"').Append($ts).Append('"')
        [void]$sb.Append(',"service":"').Append($svc).Append('"')
        [void]$sb.Append(',"level":"').Append($lvl).Append('"')
        [void]$sb.Append(',"region":"').Append($reg).Append('"')
        [void]$sb.Append(',"latency_ms":').Append($lat)
        [void]$sb.Append(',"payload_bytes":').Append($bytes)
        [void]$sb.Append(',"ok":').Append($ok)
        [void]$sb.Append(',"tags":["').Append($t1).Append('","').Append($t2).Append('"]')
        [void]$sb.Append(',"message":"Synthetic event record #').Append($i).Append(' processed for fixture validation"')
        [void]$sb.Append('}')

        $i++
        if (($i % 500) -eq 0) {
            $sw.Write($sb.ToString())
            $sb.Clear() | Out-Null
            $sw.Flush()
            if ($sw.BaseStream.Position -ge $targetBytes) {
                break
            }
        }
    }
    if ($sb.Length -gt 0) {
        $sw.Write($sb.ToString())
    }
    $sw.Write(']}')
    $sw.Flush()
} finally {
    $sw.Dispose()
}

# 2. stream-100k.jsonl (exactly 100,000 lines, valid JSONL)
$jsonlPath = Join-Path $resolvedOut "stream-100k.jsonl"
$sw = New-Object System.IO.StreamWriter($jsonlPath, $false, $utf8NoBom, 65536)
try {
    $sw.NewLine = "`n"
    $sb = New-Object System.Text.StringBuilder(32768)
    for ($line = 0; $line -lt 100000; $line++) {
        $svc = $services[$rng.Next($services.Length)]
        $lvl = $levels[$rng.Next($levels.Length)]
        $lat = $rng.Next(1, 1200)
        $code = if (($line % 23) -eq 0) { 503 } elseif (($line % 11) -eq 0) { 404 } else { 200 }
        [void]$sb.Append('{"seq":').Append($line)
        [void]$sb.Append(',"service":"').Append($svc).Append('"')
        [void]$sb.Append(',"level":"').Append($lvl).Append('"')
        [void]$sb.Append(',"status":').Append($code)
        [void]$sb.Append(',"duration_ms":').Append($lat)
        [void]$sb.Append(',"msg":"stream-entry-').Append($line).Append('"}').Append("`n")

        if (($line % 1000) -eq 999) {
            $sw.Write($sb.ToString())
            $sb.Clear() | Out-Null
        }
    }
    if ($sb.Length -gt 0) {
        $sw.Write($sb.ToString())
    }
    $sw.Flush()
} finally {
    $sw.Dispose()
}

# 3. hostile/deep-nesting.json (5,000-level nesting)
$deepPath = Join-Path $resolvedHostile "deep-nesting.json"
$sw = New-Object System.IO.StreamWriter($deepPath, $false, $utf8NoBom, 65536)
try {
    $depth = 5000
    $prefix = '{"n":' * ($depth - 1)
    $suffix = '}' * ($depth - 1)
    $sw.Write($prefix)
    $sw.Write('{"leaf":"depth-5000","ok":true}')
    $sw.Write($suffix)
    $sw.Flush()
} finally {
    $sw.Dispose()
}

# 4. hostile/bidi-spoof.json (U+202E, U+2066..U+2069)
$bidiPath = Join-Path $resolvedHostile "bidi-spoof.json"
$u202E = [char]0x202E
$u2066 = [char]0x2066
$u2067 = [char]0x2067
$u2068 = [char]0x2068
$u2069 = [char]0x2069
$u200E = [char]0x200E
$u200F = [char]0x200F
$bidiJson = @"
{
  "case": "bidi-spoof",
  "rlo_filename": "report_${u202E}fdp.exe",
  "isolate_lri": "${u2066}left-to-right-isolate${u2069}",
  "isolate_rli": "${u2067}right-to-left-isolate${u2069}",
  "isolate_fsi": "${u2068}first-strong-isolate${u2069}",
  "key_${u202E}spoof": "value_${u200E}_${u200F}_end"
}
"@
[System.IO.File]::WriteAllText($bidiPath, $bidiJson.Replace("`r`n", "`n"), $utf8NoBom)

# 5. hostile/script-breakout.json (</script><script>alert(1)</script>, U+2028/U+2029)
$scriptPath = Join-Path $resolvedHostile "script-breakout.json"
$u2028 = [char]0x2028
$u2029 = [char]0x2029
$scriptJson = @"
{
  "case": "script-breakout",
  "html_breakout": "</script><script>alert(1)</script>",
  "style_breakout": "</style><img src=x onerror=alert(1)>",
  "line_separator_literal": "before${u2028}after",
  "paragraph_separator_literal": "before${u2029}after",
  "escaped_separators": "\u2028\u2029",
  "amp_quotes": "<a href=\"javascript:alert(1)\" title='&'>click</a>"
}
"@
[System.IO.File]::WriteAllText($scriptPath, $scriptJson.Replace("`r`n", "`n"), $utf8NoBom)

# 6. hostile/crlf-bom.json (UTF-8 BOM + CRLF)
$crlfBomPath = Join-Path $resolvedHostile "crlf-bom.json"
$crlfBomJson = "{`r`n  `"encoding`": `"utf8-bom`",`r`n  `"line_ending`": `"crlf`",`r`n  `"items`": [1, 2, 3]`r`n}`r`n"
[System.IO.File]::WriteAllText($crlfBomPath, $crlfBomJson, $utf8Bom)

# 7. hostile/malformed-and-invalid-utf8.json (truncated + 0xFF 0xFE)
$malformedPath = Join-Path $resolvedHostile "malformed-and-invalid-utf8.json"
$prefixBytes = $utf8NoBom.GetBytes('{"status":"truncated","bad_bytes":"')
$invalidBytes = [byte[]]@(0xFF, 0xFE, 0x80, 0xC0, 0x22, 0x2C, 0x22, 0x75, 0x6E, 0x63, 0x6C, 0x6F, 0x73, 0x65, 0x64)
$allMalformed = New-Object byte[] ($prefixBytes.Length + $invalidBytes.Length)
[System.Buffer]::BlockCopy($prefixBytes, 0, $allMalformed, 0, $prefixBytes.Length)
[System.Buffer]::BlockCopy($invalidBytes, 0, $allMalformed, $prefixBytes.Length, $invalidBytes.Length)
[System.IO.File]::WriteAllBytes($malformedPath, $allMalformed)

$largeSize = (Get-Item $largePath).Length
Write-Output "Generated fixtures in $resolvedOut"
Write-Output "  large-50mb.json: $largeSize bytes"
Write-Output "  stream-100k.jsonl: 100000 lines"
Write-Output "  hostile/*: 5 files"
