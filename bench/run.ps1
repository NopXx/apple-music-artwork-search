# Node vs Rust backend benchmark.
#
# For each server x scenario x repeat:
#   1. start the server fresh (pointed at the local mock upstream)
#   2. record idle memory
#   3. warm up with oha, then run the timed oha load while sampling the server
#      process's memory every 100 ms
#   4. CPU = server process CPU time used during the timed run
#
# Needs: oha (cargo install oha), release builds of rust-server and bench/mock-upstream.
#   powershell -File bench/run.ps1 [-Duration 15s] [-Connections 64] [-Repeats 3]

param(
    [string]$Duration = '15s',
    [int]$Warmup = 3,
    [int]$Connections = 64,
    [int]$Repeats = 3,
    [string[]]$Only = @()
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$outDir = Join-Path $PSScriptRoot 'results'
New-Item -ItemType Directory -Force $outDir | Out-Null

$mockExe = Join-Path $root 'bench\mock-upstream\target\release\mock-upstream.exe'
$rustExe = Join-Path $root 'rust-server\target\release\artwork-server.exe'
$nodeExe = (Get-Command node).Source
$mock = 'http://127.0.0.1:4000'

$servers = @(
    @{ name = 'node';        exe = $nodeExe; args = 'server.js'; env = @{} },
    @{ name = 'rust';        exe = $rustExe; args = '';          env = @{} },
    @{ name = 'rust-1core';  exe = $rustExe; args = '';          env = @{ WORKERS = '1' } }
)
$scenarios = @(
    @{ name = 'static';      path = '/app.js' },
    @{ name = 'search-warm'; path = '/api/search?term=hello' },
    @{ name = 'search-cold'; path = '/api/search?term=cold' }
)
if ($Only.Count) { $servers = $servers | Where-Object { $Only -contains $_.name } }

function Start-Proc($exe, $argStr, $envVars) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $exe
    $psi.Arguments = $argStr
    $psi.WorkingDirectory = $root
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    foreach ($k in $envVars.Keys) { $psi.EnvironmentVariables[$k] = $envVars[$k] }
    $p = [System.Diagnostics.Process]::Start($psi)
    # drain pipes so the child never blocks on a full buffer
    $null = $p.StandardOutput.ReadToEndAsync()
    $null = $p.StandardError.ReadToEndAsync()
    return $p
}

function Wait-Up($url) {
    for ($i = 0; $i -lt 100; $i++) {
        try { $null = Invoke-WebRequest -UseBasicParsing -TimeoutSec 2 $url; return } catch { Start-Sleep -Milliseconds 100 }
    }
    throw "not up: $url"
}

function Invoke-Oha($url, $dur, [switch]$Sample, $proc) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = 'oha'
    # -w: let in-flight requests finish, so no backlog leaks into the next phase
    $psi.Arguments = "-z $dur -w -c $Connections --no-tui --output-format json `"$url`""
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $out = $p.StandardOutput.ReadToEndAsync()
    $null = $p.StandardError.ReadToEndAsync()
    $peakWs = 0; $peakPriv = 0; $samples = New-Object System.Collections.Generic.List[double]
    while (-not $p.HasExited) {
        if ($Sample) {
            $proc.Refresh()
            $ws = $proc.WorkingSet64; $pv = $proc.PrivateMemorySize64
            if ($ws -gt $peakWs) { $peakWs = $ws }
            if ($pv -gt $peakPriv) { $peakPriv = $pv }
            $samples.Add($ws)
        }
        Start-Sleep -Milliseconds 100
    }
    $p.WaitForExit()
    $avgWs = if ($samples.Count) { ($samples | Measure-Object -Average).Average } else { 0 }
    return @{ json = ($out.Result | ConvertFrom-Json); peakWs = $peakWs; peakPriv = $peakPriv; avgWs = $avgWs }
}

$mockProc = Start-Proc $mockExe '' @{ PORT = '4000' }
Wait-Up "$mock/us/browse"
$upEnv = @{ ITUNES_BASE = $mock; APPLE_MUSIC_BASE = $mock; AMP_API_BASE = $mock; GITHUB_API_BASE = $mock; PORT = '3100' }

$rows = @()
try {
    foreach ($rep in 1..$Repeats) {
        foreach ($sc in $scenarios) {
            foreach ($sv in $servers) {
                $envVars = $upEnv.Clone(); foreach ($k in $sv.env.Keys) { $envVars[$k] = $sv.env[$k] }
                $proc = Start-Proc $sv.exe $sv.args $envVars
                try {
                    Wait-Up 'http://127.0.0.1:3100/'
                    Start-Sleep -Milliseconds 1000
                    $proc.Refresh(); $idleWs = $proc.WorkingSet64

                    $url = "http://127.0.0.1:3100$($sc.path)"
                    # one sequential request first, so a warm cache means warm (no cold-start herd)
                    $null = Invoke-WebRequest -UseBasicParsing -TimeoutSec 30 $url
                    $null = Invoke-Oha $url "${Warmup}s"

                    $proc.Refresh(); $cpu0 = $proc.TotalProcessorTime.TotalMilliseconds
                    $sw = [System.Diagnostics.Stopwatch]::StartNew()
                    $r = Invoke-Oha $url $Duration -Sample $proc
                    $sw.Stop()
                    $proc.Refresh(); $cpuMs = $proc.TotalProcessorTime.TotalMilliseconds - $cpu0

                    $s = $r.json.summary
                    $total = 0; $ok = 0
                    foreach ($prop in $r.json.statusCodeDistribution.PSObject.Properties) {
                        $total += [int]$prop.Value; if ($prop.Name -eq '200') { $ok += [int]$prop.Value }
                    }
                    $errs = 0
                    if ($r.json.errorDistribution) { foreach ($prop in $r.json.errorDistribution.PSObject.Properties) { $errs += [int]$prop.Value } }
                    $row = [pscustomobject]@{
                        repeat      = $rep
                        scenario    = $sc.name
                        server      = $sv.name
                        rps         = [math]::Round($s.requestsPerSec, 0)
                        p50_ms      = [math]::Round($r.json.latencyPercentiles.p50 * 1000, 2)
                        p99_ms      = [math]::Round($r.json.latencyPercentiles.p99 * 1000, 2)
                        ok          = $ok
                        non200      = $total - $ok
                        errors      = $errs
                        cpu_cores   = [math]::Round($cpuMs / $sw.Elapsed.TotalMilliseconds, 2)
                        cpu_ms_per_1k_req = if ($ok) { [math]::Round($cpuMs / $ok * 1000, 1) } else { $null }
                        idle_mb     = [math]::Round($idleWs / 1MB, 1)
                        peak_mb     = [math]::Round($r.peakWs / 1MB, 1)
                        avg_mb      = [math]::Round($r.avgWs / 1MB, 1)
                        peak_priv_mb = [math]::Round($r.peakPriv / 1MB, 1)
                    }
                    $rows += $row
                    Write-Host ("[{0}] {1,-12} {2,-11} {3,8} rps  p99 {4,7} ms  cpu {5,5} cores  {6,6} ms/1k  mem idle {7,6} / peak {8,6} MB  err {9}" -f `
                        $rep, $sc.name, $sv.name, $row.rps, $row.p99_ms, $row.cpu_cores, $row.cpu_ms_per_1k_req, $row.idle_mb, $row.peak_mb, ($row.non200 + $row.errors))
                } finally {
                    if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
                    Start-Sleep -Milliseconds 500
                }
            }
        }
    }
} finally {
    if (-not $mockProc.HasExited) { $mockProc.Kill() }
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$rows | ConvertTo-Json -Depth 3 | Out-File -Encoding utf8 (Join-Path $outDir "raw-$stamp.json")

# Median across repeats per scenario/server
function Median($xs) { $s = @($xs | Sort-Object); $s[[int][math]::Floor(($s.Count - 1) / 2)] }
$summary = foreach ($g in ($rows | Group-Object scenario, server)) {
    $f = $g.Group[0]
    [pscustomobject]@{
        scenario = $f.scenario; server = $f.server
        rps = Median $g.Group.rps; p50_ms = Median $g.Group.p50_ms; p99_ms = Median $g.Group.p99_ms
        cpu_cores = Median $g.Group.cpu_cores; cpu_ms_per_1k_req = Median $g.Group.cpu_ms_per_1k_req
        idle_mb = Median $g.Group.idle_mb; peak_mb = Median $g.Group.peak_mb
        failures = ($g.Group | Measure-Object -Property non200 -Sum).Sum + ($g.Group | Measure-Object -Property errors -Sum).Sum
    }
}
$summary | ConvertTo-Json -Depth 3 | Out-File -Encoding utf8 (Join-Path $outDir "summary-$stamp.json")
$summary | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
Write-Host "saved: $outDir\summary-$stamp.json"
