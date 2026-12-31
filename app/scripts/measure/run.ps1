# Measures the release build of the copy that copy.mjs makes, against the invented server:
#   powershell -File scripts/measure/run.ps1 -Exe <copy.exe> -Server <fake_server.exe> -Work <folder> -Scenario startup
# startup: -StartupCase cold (empty cache), warm (seeded), disconnected (seeded, no server)
#          or recovering (seeded, real unclean app marker). These are repeat launches.
#          Add -NormalStart to read computers.json and discover the same invented server by
#          its lock and address, without VANISH_SERVER. No real server or agent is started.
#          Frame estimates include a visible fixture title, a one-letter edit through the
#          composer and a new title unique to this run. They are not display timestamps.
# idle:    30 seconds in which nothing happens, with a chat open.
# stream:  30 seconds with three writers and one open chat. Count actual deliveries.
# typing:  512 sequential single-character edits in the real composer after eight warmups.
#          -LongDraft starts with 20,001 characters. -Streams 3 streams the three first chats.
#          Acceptance and two frame callbacks are timed separately. No system input is sent.
# message: estimates time to the next present after a server send. An unrelated frame can count.
#          Needs presentmon.exe, which records only for an administrator or a member of
#          the group Performance Log Users; for others the result has no pictures.
# It stops only what it started, sends no system input, and no window stays longer than 88 seconds.
#
# To repeat all of it:
#   1. From the repository root: node app/scripts/measure/build.mjs <output folder>.
#      The app is in <output folder>/package/Vanish Measure. The copy needs an empty measurement/ folder.
#   2. In rust: cargo build --release -p vanish-client --example fake_server
#   3. startup, idle, idle with -Threads 10 and stream, with the same -Work outside the repository.
#      idle beside idle with 10 threads says what a long list costs.
# Use a quiet computer. The result names the load of every start.
param(
  [Parameter(Mandatory)][ValidateSet('startup', 'idle', 'stream', 'message', 'typing')][string]$Scenario,
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Server,
  [Parameter(Mandatory)][string]$Work,
  [ValidatePattern('^[0-9a-f]{40}$')][string]$Commit,
  [ValidateSet('cold', 'warm', 'disconnected', 'recovering')][string]$StartupCase = 'warm',
  [switch]$NormalStart,
  [switch]$LongDraft,
  [ValidateSet(0, 3)][int]$Streams = 0,
  [ValidateRange(1, 200)][int]$PiecesPerSecond = 30,
  [ValidateRange(1, 100000)][int]$Threads = 2000,
  [ValidateRange(1, 10000)][int]$Runs = 30,
  [ValidateRange(0, 65535)][int]$Port = 0
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/metrics.ps1"
if ($env:VANISH_REAL_ACCOUNTS -eq '1' -or $env:VANISH_TAILNET -eq '1') {
  throw 'Run this harness without real accounts or tailnet access.'
}
if ($NormalStart -and $Scenario -ne 'startup') { throw '-NormalStart requires -Scenario startup' }
$culture = [Globalization.CultureInfo]::InvariantCulture
$presentmon = (Get-Command presentmon.exe -ErrorAction SilentlyContinue).Source
$Work = (New-Item -ItemType Directory -Force -Path $Work).FullName
$Work = (New-Item -ItemType Directory -Path (Join-Path $Work ([guid]::NewGuid().ToString('N')))).FullName

function Set-ProfileFolder($folder) {
  $logs = "$folder\logs"
  New-Item -ItemType Directory -Force "$folder\home\vanish", $logs | Out-Null
  $script:log = "$logs\vanish.log"
  $env:LOCALAPPDATA = $env:APPDATA = "$folder\home"
  $env:ProgramFiles = ${env:ProgramFiles(x86)} = $env:ProgramW6432 = "$folder\home\programs"
  $env:PATH = "$env:SystemRoot\System32"
  $env:VANISH_HOME = "$folder\home\vanish"
  $env:VANISH_LOG_DIR = $logs
  $env:VANISH_FIXTURES = '0'
  $env:VANISH_REPLAY = '1'
  $env:VANISH_MEASURE_STATS = '1'
  $env:VANISH_SERVER = 'ws://127.0.0.1:0'
  $env:VANISH_SERVER_BIN = "$folder\no-server.exe"
  $env:VANISH_MEASURE_RUNTIME = $env:VANISH_MEASURE_REVISION = $null
  if ($NormalStart) {
    $env:VANISH_SERVER = $null
    $env:VANISH_MEASURE_RUNTIME = "$env:VANISH_HOME\userdata"
    New-Item -ItemType Directory "$env:VANISH_HOME\app" | Out-Null
    $computers = '{"version":1,"launcherId":"0123456789abcdef0123456789abcdef","machines":[{"id":"local","kind":"local"}]}'
    [IO.File]::WriteAllText("$env:VANISH_HOME\app\computers.json", $computers)
  }
}

function Load { (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average }

$sentAt = [Collections.Generic.List[long]]::new()

function Start-Server($streaming, $pieces) {
  $numbers = @($Threads, $streaming, $Port, 5, $pieces)
  if ($Scenario -eq 'startup') { $numbers += $env:VANISH_MEASURE_REVISION }
  $info = [Diagnostics.ProcessStartInfo]::new($Server, ($numbers -join ' '))
  $info.UseShellExecute = $false
  $info.CreateNoWindow = $true
  $info.RedirectStandardInput = $info.RedirectStandardOutput = $true
  $p = [Diagnostics.Process]::Start($info)
  try {
    $address = Read-ServerLine $p
    if ($address -notmatch '^ws://127\.0\.0\.1:\d+$') { throw 'unexpected fixture address' }
  } catch {
    if (!$p.HasExited) { $p.Kill(); $p.WaitForExit() }
    throw
  }
  if (!$NormalStart) { $env:VANISH_SERVER = $address }
  $p
}

function Start-App($chat) {
  $env:VANISH_MEASURE_CHAT = $chat
  $p = Start-Process $Exe -PassThru
  Start-Process "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', "`$p = Get-Process -Id $($p.Id); if (-not `$p.WaitForExit(88000)) { `$p.Kill() }"
  $p
}

# Milliseconds from the start of the process to a line of the app's log.
function Wait-Line($text, $app, $limit = 40, $step = 25) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while ($clock.Elapsed.TotalSeconds -lt $limit) {
    $contents = Get-Content -LiteralPath $log -Raw -ErrorAction SilentlyContinue
    $time = Get-LogTime $contents $text $app.StartTime
    if ($null -ne $time) { return $time }
    if ($app.HasExited) { throw "the app ended ($($app.ExitCode)) before: $text" }
    Start-Sleep -Milliseconds $step
  }
  throw "not in the log after $limit s: $text"
}

function Wait-Seed($app) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  do {
    $sequence = Get-SeedSequence "$env:VANISH_HOME/app/client/s-local"
    if ($sequence) { return $sequence }
    if ($app.HasExited -or $clock.Elapsed.TotalSeconds -gt 20) { throw 'the app did not save both list and chat' }
    Start-Sleep -Milliseconds 25
  } while ($true)
}

function Sample($p) {
  $p.Refresh()
  if ($p.HasExited) { throw 'a measured process ended before the sample' }
  [ordered]@{
    cpu = $p.TotalProcessorTime.TotalSeconds
    peakWorkingSetMB = [math]::Round($p.PeakWorkingSet64 / 1MB, 1)
    privateBytesMB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    workingSetMB = [math]::Round($p.WorkingSet64 / 1MB, 1)
    threads = $p.Threads.Count
  }
}

$result = [ordered]@{ scenario = $Scenario; at = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'); threads = $Threads; loadBefore = (Load) }
$streaming = @{ startup = 0; idle = 0; stream = 3; message = 1; typing = $Streams }[$Scenario]
if ($streaming -gt $Threads) { throw 'each fixture writer needs its own chat' }
if ($Commit) { $result.commit = $Commit }
$pieces = if ($Scenario -eq 'message') { 1 } else { $PiecesPerSecond }
$app = $null; $pm = $null; $srv = $null
try {
  if ($Scenario -eq 'startup') {
    $result.startupCase = $StartupCase
    $result.normalStart = $NormalStart.IsPresent
    $seed = "$Work\0"
    $first = if ($StartupCase -eq 'cold') { 1 } else { 0 }
    $starts = @(foreach ($i in $first..$Runs) {
      Set-ProfileFolder "$Work\$i"
      $env:VANISH_MEASURE_REVISION = "$i"
      $offline = $i -gt 0 -and $StartupCase -eq 'disconnected'
      if ($i -gt 0 -and $first -eq 0) {
        New-Item -ItemType Directory -Force "$env:VANISH_HOME\app" | Out-Null
        foreach ($name in 'client', 'pending') {
          $source = "$seed\home\vanish\app\$name"
          if (Test-Path -LiteralPath $source) {
            Copy-Item -LiteralPath $source -Destination "$env:VANISH_HOME\app\$name" -Recurse
          }
        }
        if ($StartupCase -eq 'recovering') {
          Copy-Item -LiteralPath "$seed\logs\session.lock" -Destination "$env:VANISH_LOG_DIR\session.lock"
        }
      }
      if (!$offline) { $srv = Start-Server $streaming $pieces }
      $app = Start-App 'thread-0'
      $picture = Wait-Line 'first picture' $app
      $list = Wait-Line 'list on screen' $app
      $message = Wait-Line 'chat message loaded' $app
      $live = if (!$offline) { Wait-Line 'live title on screen' $app }
      if (!$offline) { $null = Wait-Line 'chat synchronized' $app }
      $marker = Get-SessionMarker (Get-Content -LiteralPath $log -Raw) $Commit ($i -gt 0 -and $StartupCase -eq 'recovering')
      if ($i -eq 0) {
        $seedSequence = Wait-Seed $app
        $result.seedSequence = $seedSequence
      } else {
        $inputTime = Wait-Line 'input on screen' $app
        $appSample = Sample $app
        $serverSample = if (!$offline) { Sample $srv }
        $workload = if (!$offline) { Read-Workload $srv $sentAt }
        if (!$offline -and $first -eq 0 -and $workload.afterSequence -ne $seedSequence) {
          throw "expected chat resume cursor $seedSequence, got $($workload.afterSequence)"
        }
        if ($first -eq 1 -and $null -ne $workload.afterSequence) { throw 'cold start unexpectedly resumed a chat' }
      }
      Stop-Process -Id $app.Id -Force; $app.WaitForExit()
      if ($srv -and !$srv.HasExited) { $srv.Kill(); $srv.WaitForExit() }
      if ($i -gt 0) {
        [pscustomobject]@{
          picture = $picture; list = $list; message = $message; input = $inputTime
          live = $live; markerUs = $marker; load = (Load)
          app = $appSample; server = $serverSample; workload = $workload
        }
      }
    })
    $result.runs = $starts
    $result += Get-StartupStats $starts
  }
  elseif ($Scenario -eq 'typing') {
    Set-ProfileFolder $Work
    $srv = Start-Server $streaming $pieces
    $env:VANISH_MEASURE_REVISION = if ($LongDraft) { 'type-long' } else { 'type-short' }
    $result.initialCharacters = if ($LongDraft) { 20001 } else { 0 }
    $result.streams = $Streams
    $result.requestedPiecesPerSecond = if ($Streams) { $pieces } else { 0 }
    $initial = Read-Workload $srv $sentAt
    $app = Start-App 'thread-0'
    $null = Wait-Line 'typing finished' $app 80 500
    $result.app = Sample $app
    $result.server = Sample $srv
    $result.workload = Get-StreamCounts $initial (Read-Workload $srv $sentAt) $streaming $pieces
    $lines = (Get-Content -LiteralPath $log -Raw) -join ''
    $null = Get-SessionMarker $lines $Commit $false
    if ($lines -notmatch 'typing finished (\d+) (\d+) (\d+)') { throw 'The draft or the clock changed.' }
    $result.count = [int]$Matches[1]
    $result.endInView = [int]$Matches[2]
    $result.finalCharacters = [int]$Matches[3]
    if ($result.count -ne 512) { throw 'Incomplete typing run' }
    foreach ($metric in 'accepted', 'first', 'second') {
      if ($lines -notmatch "typing $metric (\d+) (\d+) (\d+) (\d+)") { throw "Missing $metric times" }
      $result[$metric] = @{ p50Ms = [int]$Matches[1]; p95Ms = [int]$Matches[2]; p99Ms = [int]$Matches[3]; worstMs = [int]$Matches[4] }
    }
  }
  else {
    Set-ProfileFolder $Work
    $srv = Start-Server $streaming $pieces
    $app = Start-App 'thread-0'
    $null = Wait-Line 'list on screen' $app
    $null = Wait-Line 'chat message loaded' $app
    $null = Wait-Line 'chat synchronized' $app
    $null = Get-SessionMarker (Get-Content -LiteralPath $log -Raw) $Commit $false
    Start-Sleep 10
    if ($Scenario -eq 'message') {
      $csv = "$Work\present.csv"
      $pm = Start-Process $presentmon -ArgumentList '--process_id', $app.Id, '--output_file', ('"' + $csv + '"'), '--date_time', '--session_name', "VanishMeasure-$PID", '--no_console_stats', '--terminate_on_proc_exit' -PassThru -WindowStyle Hidden
    }
    $initial = Read-Workload $srv $sentAt
    $appStart = Get-CpuReading $app
    $serverStart = Get-CpuReading $srv
    Start-Sleep 30
    $appEnd = Get-CpuReading $app
    $serverEnd = Get-CpuReading $srv
    $result.workload = Get-StreamCounts $initial (Read-Workload $srv $sentAt) $streaming $pieces
    $result.app = Sample $app
    $result.server = Sample $srv
    $result.app.window = Get-WindowUse $appStart $appEnd
    $result.server.window = Get-WindowUse $serverStart $serverEnd
    # Keep the expensive private working set query outside both CPU samples.
    foreach ($pair in @(@($app, $result.app), @($srv, $result.server))) {
      $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$($pair[0].Id)"
      $pair[1].privateWorkingSetMB = [math]::Round($perf.WorkingSetPrivate / 1MB, 1)
    }
    # Existing consumers of the app-only results.
    $result.cpuSeconds = $result.app.window.cpuSeconds
    $result.cpuPercentOfOneCore = $result.app.window.cpuPercentOfOneCore
    $result.memory = $result.app
  }
}
catch {
  $result.error = "$_"
  $result.errorLine = $_.InvocationInfo.ScriptLineNumber
}
finally {
  if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
  if ($pm -and -not $pm.WaitForExit(15000)) { Stop-Process -Id $pm.Id -Force }
  if ($srv -and -not $srv.HasExited) { Stop-Process -Id $srv.Id -Force }
}
if ($Scenario -eq 'message' -and (Test-Path "$Work\present.csv")) {
  $rows = @(Import-Csv "$Work\present.csv")
  $result.presents = $rows.Count
  if ($rows.Count) {
    $names = @($rows[0].PSObject.Properties.Name)
    $result.columns = $names -join ' '
    $time = @($names | Where-Object { $_ -match 'DateTime' })[0]
    $shown = @($names | Where-Object { $_ -match 'UntilDisplayed|DisplayLatency' })[0]
    $presents = @($rows | ForEach-Object {
      $at = [DateTimeOffset]::Parse($_.$time.Substring(0, [math]::Min(27, $_.$time.Length)), $culture)
      $more = 0.0
      if ($shown) { $null = [double]::TryParse($_.$shown, [Globalization.NumberStyles]::Float, $culture, [ref]$more) }
      $at.UtcTicks / 10000.0 + $more
    })
    $epoch = [DateTimeOffset]::new(1970, 1, 1, 0, 0, 0, [TimeSpan]::Zero).UtcTicks / 10000.0
    $waits = @($sentAt | ForEach-Object {
      $sent = $epoch + [double]$_ / 1000
      if ($sent -gt $presents[0] -and $sent -lt $presents[-1]) {
        $next = $presents | Where-Object { $_ -ge $sent } | Select-Object -First 1
        [math]::Round($next - $sent, 1)
      }
    })
    $result.messageToScreenMs = $waits
    if ($waits.Count) { $result.messageToScreenMedianMs = Get-Median $waits; $result.messageToScreenWorstMs = ($waits | Measure-Object -Maximum).Maximum }
  }
}
$result.loadAfter = (Load)
$result | ConvertTo-Json -Depth 7
