# Measures the release build of the copy that copy.mjs makes, against the invented server:
#   powershell -File scripts/measure/run.ps1 -Exe <copy.exe> -Server <fake_server.exe> -Work <folder> -Scenario startup
# startup: -StartupCase cold (empty cache), warm (seeded), disconnected (seeded, no server)
#          or recovering (seeded, real unclean app marker). These are repeat launches.
#          Add -NormalStart to read computers.json and discover the same invented server by
#          its lock and address, without VANISH_SERVER. No real server or agent is started.
#          Frame estimates include a visible fixture title, a one-letter edit through the
#          composer and a new title unique to this run. They are not display timestamps.
# idle:    30 seconds in which nothing happens, with a chat open.
# stream:  30 seconds in which three chats stream and one of them is open.
# typing:  512 sequential single-character edits in the real composer after eight warmups.
#          -LongDraft starts with 20,001 characters. -Streams 3 streams the three first chats.
#          Acceptance and two frame callbacks are timed separately. No system input is sent.
# message: estimates time to the next present after a server send. An unrelated frame can count.
#          Needs presentmon.exe, which records only for an administrator or a member of
#          the group Performance Log Users; for others the result has no pictures.
# It stops only what it started, sends no system input, and no window stays longer than 88 seconds.
#
# To repeat all of it:
#   1. In app: node scripts/measure/copy.mjs <folder>, then in <folder>: nsh package --offline
#      --target windows . (compiles the app's Rust for release again, which takes long).
#   2. In rust: cargo build --release -p vanish-client --example fake_server
#   3. startup, idle, idle with -Threads 10 and stream, with the same -Work outside the repository.
#      idle beside idle with 10 threads says what a long list costs.
# Leave out the first idle in a new -Work: it used 87 MB, later ones 65. Nothing else may run on the
# computer: beside builds a start took 0.9 to 2 seconds. The result names the load of every start.
param(
  [Parameter(Mandatory)][ValidateSet('startup', 'idle', 'stream', 'message', 'typing')][string]$Scenario,
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Server,
  [Parameter(Mandatory)][string]$Work,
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
if ($env:VANISH_REAL_ACCOUNTS -eq '1' -or $env:VANISH_TAILNET -eq '1') {
  throw 'Run this harness without real accounts or tailnet access.'
}
if ($NormalStart -and $Scenario -ne 'startup') { throw '-NormalStart requires -Scenario startup' }
$culture = [Globalization.CultureInfo]::InvariantCulture
$presentmon = (Get-Command presentmon.exe -ErrorAction SilentlyContinue).Source
$Work = (New-Item -ItemType Directory -Force -Path $Work).FullName
if ($Scenario -eq 'startup') {
  $Work = (New-Item -ItemType Directory -Path (Join-Path $Work ([guid]::NewGuid().ToString('N')))).FullName
}

function Set-ProfileFolder($folder) {
  $logs = "$folder\logs"
  if ($Scenario -ne 'startup') { $logs = Join-Path $logs ([guid]::NewGuid().ToString('N')) }
  New-Item -ItemType Directory -Force "$folder\home\vanish", $logs | Out-Null
  $script:log = "$logs\vanish.log"
  $script:serverOutput = "$folder\server.txt"
  $env:LOCALAPPDATA = $env:APPDATA = "$folder\home"
  $env:ProgramFiles = ${env:ProgramFiles(x86)} = $env:ProgramW6432 = "$folder\home\programs"
  $env:PATH = "$env:SystemRoot\System32"
  $env:VANISH_HOME = "$folder\home\vanish"
  $env:VANISH_LOG_DIR = $logs
  $env:VANISH_FIXTURES = '0'
  $env:VANISH_REPLAY = '1'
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

function Start-Server($streaming, $pieces) {
  $numbers = @($Threads, $streaming, $Port, 5, $pieces)
  if ($Scenario -eq 'startup') { $numbers += $env:VANISH_MEASURE_REVISION }
  $p = Start-Process $Server -ArgumentList $numbers -PassThru -WindowStyle Hidden -RedirectStandardOutput $serverOutput
  $clock = [Diagnostics.Stopwatch]::StartNew()
  do {
    if ($p.HasExited) { throw 'the invented server did not start' }
    if ($clock.Elapsed.TotalSeconds -gt 20) { $p.Kill(); $p.WaitForExit(); throw 'the invented server did not start' }
    Start-Sleep -Milliseconds 50
    $address = Get-Content -LiteralPath $serverOutput -TotalCount 1 -ErrorAction SilentlyContinue
  } until ($address -match '^ws://127\.0\.0\.1:\d+$')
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
  # The app can still be appending the entry. Only time complete, timestamped lines.
  $entry = '(?m)^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z) ' + [regex]::Escape($text) + '(?: [^\r\n]*)?\r?\n'
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while ($clock.Elapsed.TotalSeconds -lt $limit) {
    $contents = Get-Content -LiteralPath $log -Raw -ErrorAction SilentlyContinue
    # A growing file can yield more than one chunk. Match the complete text once.
    $row = [regex]::Match(($contents -join ''), $entry)
    if ($row.Success) {
      $at = [DateTimeOffset]::Parse($row.Groups[1].Value, $culture)
      return [math]::Round(($at - [DateTimeOffset]$app.StartTime).TotalMilliseconds)
    }
    if ($app.HasExited) { throw "the app ended ($($app.ExitCode)) before: $text" }
    Start-Sleep -Milliseconds $step
  }
  throw "not in the log after $limit s: $text"
}

function Sample($id) {
  $p = Get-Process -Id $id
  $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess=$id"
  [pscustomobject]@{
    cpu = $p.TotalProcessorTime.TotalSeconds
    privateWorkingSetMB = [math]::Round($perf.WorkingSetPrivate / 1MB, 1)
    privateBytesMB = [math]::Round($p.PrivateMemorySize64 / 1MB, 1)
    workingSetMB = [math]::Round($p.WorkingSet64 / 1MB, 1)
    threads = $p.Threads.Count
  }
}

function Median($values) {
  $s = @($values | Sort-Object)
  ($s[[math]::Floor(($s.Count - 1) / 2)] + $s[[math]::Ceiling(($s.Count - 1) / 2)]) / 2
}

$result = [ordered]@{ scenario = $Scenario; at = (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'); threads = $Threads; loadBefore = (Load) }
$streaming = @{ startup = 0; idle = 0; stream = 3; message = 1; typing = $Streams }[$Scenario]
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
        Copy-Item -LiteralPath "$seed\home\vanish\app\client" -Destination "$env:VANISH_HOME\app\client" -Recurse
        if ($StartupCase -eq 'recovering') {
          Copy-Item -LiteralPath "$seed\logs\session.lock" -Destination "$env:VANISH_LOG_DIR\session.lock"
        }
      }
      if (!$offline) { $srv = Start-Server $streaming $pieces }
      $app = Start-App 'thread-0'
      $picture = Wait-Line 'first picture' $app
      $list = Wait-Line 'list on screen' $app
      $live = if (!$offline) { Wait-Line 'live title on screen' $app }
      if ($i -eq 0) {
        # The client coalesces cache saves. Check it really published the fixture.
        Start-Sleep -Seconds 2
        if (!(Test-Path -LiteralPath "$env:VANISH_HOME\app\client\s-local\shell.json")) { throw 'no cached list' }
      } else {
        $inputTime = Wait-Line 'input on screen' $app
        $lines = Get-Content -LiteralPath $log
        if ([bool]($lines -match 'the last run ended without a normal end') -ne ($StartupCase -eq 'recovering')) {
          throw 'unexpected crash recovery state'
        }
        $marker = [regex]::Match(($lines -join ' '), 'session marker (\d+) us')
        if (!$marker.Success) { throw 'session marker timing missing' }
      }
      Stop-Process -Id $app.Id -Force; $app.WaitForExit()
      if ($srv -and !$srv.HasExited) { $srv.Kill(); $srv.WaitForExit() }
      if ($i -gt 0) {
        [pscustomobject]@{ picture = $picture; list = $list; input = $inputTime; live = $live; markerUs = [long]$marker.Groups[1].Value; load = (Load) }
      }
    })
    $result.runs = $starts
    $result.count = $starts.Count
    foreach ($metric in 'picture', 'list', 'input', 'live') {
      if ($metric -eq 'live' -and $StartupCase -eq 'disconnected') { continue }
      $values = $starts.$metric
      $result["${metric}MedianMs"] = Median $values
      $result["${metric}BestMs"] = ($values | Measure-Object -Minimum).Minimum
      $result["${metric}WorstMs"] = ($values | Measure-Object -Maximum).Maximum
    }
    $result.markerMedianUs = Median $starts.markerUs
  }
  elseif ($Scenario -eq 'typing') {
    Set-ProfileFolder $Work
    $srv = Start-Server $streaming $pieces
    $env:VANISH_MEASURE_REVISION = if ($LongDraft) { 'type-long' } else { 'type-short' }
    $result.initialCharacters = if ($LongDraft) { 20001 } else { 0 }
    $result.streams = $Streams
    $result.requestedPiecesPerSecond = if ($Streams) { $pieces } else { 0 }
    $app = Start-App 'thread-0'
    $null = Wait-Line 'typing finished' $app 80 500
    $lines = (Get-Content -LiteralPath $log) -join "`n"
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
    Start-Sleep 10
    if ($Scenario -eq 'message') {
      $csv = "$Work\present.csv"
      Remove-Item $csv -ErrorAction SilentlyContinue
      $pm = Start-Process $presentmon -ArgumentList '--process_id', $app.Id, '--output_file', $csv, '--date_time', '--session_name', 'VanishMeasure', '--stop_existing_session', '--no_console_stats', '--terminate_on_proc_exit' -PassThru -WindowStyle Hidden
    }
    $before = Sample $app.Id
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep 30
    $seconds = $clock.Elapsed.TotalSeconds
    $after = Sample $app.Id
    $result.cpuSeconds = [math]::Round($after.cpu - $before.cpu, 3)
    $result.cpuPercentOfOneCore = [math]::Round(($after.cpu - $before.cpu) / $seconds * 100, 1)
    $result.memory = $after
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
    $waits = @(Get-Content -LiteralPath $serverOutput | Where-Object { $_ -like 'sent *' } | ForEach-Object {
      $sent = $epoch + [double]$_.Substring(5) / 1000
      if ($sent -gt $presents[0] -and $sent -lt $presents[-1]) {
        $next = $presents | Where-Object { $_ -ge $sent } | Select-Object -First 1
        [math]::Round($next - $sent, 1)
      }
    })
    $result.messageToScreenMs = $waits
    if ($waits.Count) { $result.messageToScreenMedianMs = Median $waits; $result.messageToScreenWorstMs = ($waits | Measure-Object -Maximum).Maximum }
  }
}
$result.loadAfter = (Load)
$result | ConvertTo-Json -Depth 5
