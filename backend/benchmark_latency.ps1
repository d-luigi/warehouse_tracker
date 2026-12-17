param(
    [string]$GoApi = "http://127.0.0.1:8081",
    [string]$RustApi = "http://127.0.0.1:8080",
    [int]$Samples = 250,
    [string]$OutputDirectory = $PSScriptRoot
)

$ErrorActionPreference = "Stop"
$routes = @(
    [pscustomobject]@{ Name = "Health"; Path = "/api/health" },
    [pscustomobject]@{ Name = "Summary"; Path = "/api/summary" },
    [pscustomobject]@{ Name = "Item list (1,000)"; Path = "/api/items" }
)
$clients = @{
    Go = [System.Net.Http.HttpClient]::new()
    Rust = [System.Net.Http.HttpClient]::new()
}
$baseUrls = @{ Go = $GoApi.TrimEnd('/'); Rust = $RustApi.TrimEnd('/') }
$times = @{ Go = @{}; Rust = @{} }

function Measure-Request([string]$Base, [string]$Path, [System.Net.Http.HttpClient]$Client) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $response = $Client.GetAsync("$Base$Path").GetAwaiter().GetResult()
    $null = $response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult()
    $watch.Stop()
    if (-not $response.IsSuccessStatusCode) {
        throw "Request $Base$Path returned HTTP $([int]$response.StatusCode)"
    }
    $response.Dispose()
    return $watch.Elapsed.TotalMilliseconds
}

try {
    foreach ($route in $routes) {
        foreach ($runtime in @("Go", "Rust")) {
            $times[$runtime][$route.Name] = [System.Collections.Generic.List[double]]::new()
            1..20 | ForEach-Object {
                $null = Measure-Request $baseUrls[$runtime] $route.Path $clients[$runtime]
            }
        }
        for ($i = 0; $i -lt $Samples; $i++) {
            $order = if (($i % 2) -eq 0) { @("Go", "Rust") } else { @("Rust", "Go") }
            foreach ($runtime in $order) {
                $ms = Measure-Request $baseUrls[$runtime] $route.Path $clients[$runtime]
                $times[$runtime][$route.Name].Add($ms)
            }
        }
    }

    function Percentile([double[]]$Values, [double]$P) {
        $sorted = @($Values | Sort-Object)
        $index = [Math]::Max(0, [Math]::Ceiling($P * $sorted.Count) - 1)
        return [double]$sorted[$index]
    }

    $results = foreach ($route in $routes) {
        foreach ($runtime in @("Go", "Rust")) {
            $values = [double[]]$times[$runtime][$route.Name].ToArray()
            [pscustomobject]@{
                route = $route.Name
                runtime = $runtime
                samples = $values.Count
                p50_ms = [Math]::Round((Percentile $values 0.50), 3)
                p95_ms = [Math]::Round((Percentile $values 0.95), 3)
            }
        }
    }

    $jsonPath = Join-Path $OutputDirectory "latency-results.json"
    $svgPath = Join-Path $OutputDirectory "latency-comparison.svg"
    $results | ConvertTo-Json -Depth 3 | Set-Content -Encoding utf8 $jsonPath

    $max = [Math]::Ceiling((($results | Measure-Object p95_ms -Maximum).Maximum) * 1.2)
    if ($max -lt 1) { $max = 1 }
    $width = 760; $height = 480; $left = 88; $right = 26; $top = 62; $bottom = 118
    $plotH = $height - $top - $bottom; $plotW = $width - $left - $right
    $barW = 48
    $svg = [System.Text.StringBuilder]::new()
    $null = $svg.AppendLine("<svg xmlns=`"http://www.w3.org/2000/svg`" width=`"$width`" height=`"$height`" viewBox=`"0 0 $width $height`">")
    $null = $svg.AppendLine('<rect width="100%" height="100%" fill="#ffffff"/>')
    $null = $svg.AppendLine('<text x="32" y="34" font-family="Arial,sans-serif" font-size="19" font-weight="700" fill="#17212b">Go vs Rust API latency (local, milliseconds)</text>')
    $null = $svg.AppendLine('<text x="32" y="54" font-family="Arial,sans-serif" font-size="11" fill="#596773">P50 bars with P95 whiskers · same local PostgreSQL · 1,000 seeded items · 250 requests per route/runtime</text>')
    for ($tick = 0; $tick -le 4; $tick++) {
        $value = [Math]::Round($max * $tick / 4, 1)
        $y = $top + $plotH - ($plotH * $tick / 4)
        $null = $svg.AppendLine("<line x1=`"$left`" y1=`"$y`" x2=`"$($width-$right)`" y2=`"$y`" stroke=`"#e4e9ed`"/>")
        $null = $svg.AppendLine("<text x=`"$($left-12)`" y=`"$($y+4)`" text-anchor=`"end`" font-family=`"Arial,sans-serif`" font-size=`"11`" fill=`"#596773`">$value</text>")
    }
    $colors = @{ Go = "#667085"; Rust = "#278267" }
    for ($j = 0; $j -lt $routes.Count; $j++) {
        $center = $left + $plotW * ($j + 0.5) / $routes.Count
        $route = $routes[$j]
        foreach ($k in 0..1) {
            $runtime = @("Go", "Rust")[$k]
            $datum = $results | Where-Object { $_.route -eq $route.Name -and $_.runtime -eq $runtime }
            $x = $center + ($(if ($k -eq 0) { -$barW - 7 } else { 7 }))
            $p50h = $plotH * $datum.p50_ms / $max
            $p95h = $plotH * $datum.p95_ms / $max
            $baseY = $top + $plotH
            $p50y = $baseY - $p50h
            $p95y = $baseY - $p95h
            $mid = $x + $barW / 2
            $null = $svg.AppendLine("<rect x=`"$x`" y=`"$p50y`" width=`"$barW`" height=`"$p50h`" rx=`"3`" fill=`"$($colors[$runtime])`"/>")
            $null = $svg.AppendLine("<line x1=`"$mid`" y1=`"$p50y`" x2=`"$mid`" y2=`"$p95y`" stroke=`"#17212b`" stroke-width=`"2`"/><line x1=`"$($mid-7)`" y1=`"$p95y`" x2=`"$($mid+7)`" y2=`"$p95y`" stroke=`"#17212b`" stroke-width=`"2`"/>")
            $null = $svg.AppendLine("<text x=`"$mid`" y=`"$($p50y-7)`" text-anchor=`"middle`" font-family=`"Arial,sans-serif`" font-size=`"10`" fill=`"#17212b`">$($datum.p50_ms)</text>")
        }
        $null = $svg.AppendLine("<text x=`"$center`" y=`"$($top+$plotH+23)`" text-anchor=`"middle`" font-family=`"Arial,sans-serif`" font-size=`"12`" fill=`"#17212b`">$($route.Name)</text>")
    }
    $null = $svg.AppendLine('<rect x="265" y="440" width="12" height="12" rx="2" fill="#667085"/><text x="283" y="450" font-family="Arial,sans-serif" font-size="11" fill="#17212b">Go p50</text>')
    $null = $svg.AppendLine('<rect x="360" y="440" width="12" height="12" rx="2" fill="#278267"/><text x="378" y="450" font-family="Arial,sans-serif" font-size="11" fill="#17212b">Rust p50</text>')
    $null = $svg.AppendLine('<line x1="463" y1="446" x2="463" y2="434" stroke="#17212b" stroke-width="2"/><line x1="457" y1="434" x2="469" y2="434" stroke="#17212b" stroke-width="2"/><text x="475" y="450" font-family="Arial,sans-serif" font-size="11" fill="#17212b">P95 whisker</text>')
    $null = $svg.AppendLine('</svg>')
    Set-Content -Encoding utf8 -NoNewline $svgPath $svg.ToString()
    $results | Format-Table -AutoSize
    Write-Output "Wrote $svgPath and $jsonPath"
}
finally {
    $clients.Values | ForEach-Object { $_.Dispose() }
}
