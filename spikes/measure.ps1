# Reproducible F3 bench: native (egui) vs Tauri 2.
#
# Usage: powershell -File spikes/measure.ps1   (run from the repo root)
#
# Measures, per prototype:
#   - release binary size
#   - idle RAM after 4 s (working set; WebView2 children included for Tauri)
#   - app startup time (APP_READY, printed by the app itself)
#   - trigger -> overlay-visible latency (SELFTEST_RESULT, shared native path)

$ErrorActionPreference = 'Continue'
$target = Join-Path $PSScriptRoot 'target\release'

Write-Host "== Build release =="
Push-Location $PSScriptRoot   # resolves spikes/rust-toolchain.toml
cargo build --release --workspace
if ($LASTEXITCODE -ne 0) { Write-Error "build failed"; exit 1 }

function Measure-Spike {
    param(
        [string]$Exe,
        [string]$WebViewDataDirToken   # match msedgewebview2 children, '' for native
    )

    $exePath = Join-Path $target $Exe
    $sizeKb = [math]::Round((Get-Item $exePath).Length / 1KB)

    # --- idle RAM + APP_READY after 4 s (stdout -> temp file) ---
    $outFile = New-TemporaryFile
    $proc = Start-Process -FilePath $exePath -PassThru `
            -RedirectStandardOutput $outFile -RedirectStandardError "$outFile.err"
    Start-Sleep -Seconds 6   # enough for APP_READY + the 3 s FPS probe
    $proc.Refresh()
    $ramKb = 0
    if (-not $proc.HasExited) { $ramKb = [math]::Round($proc.WorkingSet64 / 1KB) }
    if ($WebViewDataDirToken) {
        $wv = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" -ErrorAction SilentlyContinue |
              Where-Object { $_.CommandLine -like "*$WebViewDataDirToken*" }
        $ramKb += [math]::Round((($wv | Measure-Object WorkingSetSize -Sum).Sum) / 1KB)
    }
    if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
    if ($WebViewDataDirToken) {
        Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" -ErrorAction SilentlyContinue |
            Where-Object { $_.CommandLine -like "*$WebViewDataDirToken*" } |
            ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    }
    $appOut = Get-Content $outFile -Raw -ErrorAction SilentlyContinue
    Remove-Item $outFile, "$outFile.err" -Force -ErrorAction SilentlyContinue
    $ready = if ($appOut -match 'APP_READY \w+ ms=([\d.]+)') { [double]$Matches[1] } else { -1 }
    $fps = if ($appOut -match '_FPS ([\d.]+)') { [double]$Matches[1] } else { -1 }

    # --- overlay latency (separate invocation, exits by itself) ---
    $latOut = & $exePath --self-test-overlay 2>&1 | Out-String
    $lat = if ($latOut -match 'SELFTEST_RESULT n=(\d+) median_ms=([\d.]+)') { [double]$Matches[2] } else { -1 }

    [pscustomobject]@{
        Exe          = $Exe
        SizeKB       = $sizeKb
        IdleRamKB    = $ramKb
        AppReadyMs   = $ready
        Fps          = $fps
        OverlayMedMs = $lat
    }
}

$native = Measure-Spike -Exe 'native-spike.exe' -WebViewDataDirToken ''
$tauri  = Measure-Spike -Exe 'tauri-spike.exe'  -WebViewDataDirToken 'dev.pixtray.spike.tauri'

Write-Host "`n== Results =="
$native, $tauri | Format-Table -AutoSize
