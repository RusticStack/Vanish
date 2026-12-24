# Measures the release build of the copy that copy.mjs makes, against the invented server:
#   powershell -File scripts/measure/run.ps1 -Exe <the copy's program> -Server <fake_server.exe> -Scenario startup
# startup: from the start of the process to the first picture, with the list of the last run.
# idle:    30 seconds in which nothing happens, with a chat open.
# stream:  30 seconds in which three chats stream and one of them is open.
# message: from the moment the server sends a piece of an answer until the next picture is on
#          screen. Needs presentmon.exe, which records only for an administrator or a member of
#          the group Performance Log Users; for others the result has no pictures.
# It stops only what it started, sends no input, and no window stays longer than 88 seconds.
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
  [Parameter(Mandatory)][ValidateSet('startup', 'idle', 'stream', 'message')][string]$Scenario,
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Server,
  [Parameter(Mandatory)][string]$Work,
  [int]$Threads = 2000,
  [int]$Runs = 10,
  [int]$Port = 47861
)
$ErrorActionPreference = 'Stop'
$culture = [Globalization.CultureInfo]::InvariantCulture
$log = "$Work\logs\vanish.log"
$presentmon = (Get-Command presentmon.exe -ErrorAction SilentlyContinue).Source
New-Item -ItemType Directory -Force "$Work\home", "$Work\logs" | Out-Null

function Load { (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average }

function Start-Server($streaming, $pieces) {
  $p = Start-Process $Server -ArgumentList $Threads, $streaming, $Port, 5, $pieces -PassThru -WindowStyle Hidden -RedirectStandardOutput "$Work\server.txt"
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while (-not (Get-Content "$Work\server.txt" -ErrorAction SilentlyContinue)) {
    if ($p.HasExited -or $clock.Elapsed.TotalSeconds -gt 20) { throw 'the invented server did not start' }
    Start-Sleep -Milliseconds 50
  }
  $p
}

function Start-App($chat) {
  Get-ChildItem "$Work\logs" -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force
  $env:LOCALAPPDATA = "$Work\home"
  $env:APPDATA = "$Work\home"
  # Nothing of this computer's own programs, and not its Tailscale.
  $env:ProgramFiles = ${env:ProgramFiles(x86)} = $env:ProgramW6432 = "$Work\home\programs"
  $env:PATH = "$env:SystemRoot\System32"
  $env:VANISH_HOME = "$Work\home\vanish"
  $env:VANISH_LOG_DIR = "$Work\logs"
  $env:VANISH_SERVER = "ws://127.0.0.1:$Port"
  $env:VANISH_FIXTURES = '0'
  $env:VANISH_REPLAY = '1'
  $env:VANISH_MEASURE_CHAT = $chat
  $p = Start-Process $Exe -PassThru
  Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', "`$p = Get-Process -Id $($p.Id); if (-not `$p.WaitForExit(88000)) { `$p.Kill() }"
  $p
}

# Milliseconds from the start of the process to a line of the app's log.
function Wait-Line($text, $app) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  while ($clock.Elapsed.TotalSeconds -lt 40) {
    # In brackets it is read to its end: left halfway, it stays open and cannot be deleted.
    $line = (Get-Content $log -ErrorAction SilentlyContinue) | Where-Object { $_ -like "*$text*" } | Select-Object -First 1
    if ($line) {
      $at = [DateTimeOffset]::Parse($line.Split(' ')[0], $culture)
      return [math]::Round(($at - [DateTimeOffset]$app.StartTime).TotalMilliseconds)
    }
    if ($app.HasExited) { throw "the app ended ($($app.ExitCode)) before: $text" }
    Start-Sleep -Milliseconds 25
  }
  throw "not in the log after 40 s: $text"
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
$streaming = @{ startup = 0; idle = 0; stream = 3; message = 1 }[$Scenario]
$pieces = if ($Scenario -eq 'message') { 1 } else { 30 }
$srv = Start-Server $streaming $pieces
$app = $null; $pm = $null
try {
  if ($Scenario -eq 'startup') {
    # The first run fills the cache the others start with.
    $starts = foreach ($i in 0..$Runs) {
      $app = Start-App ''
      $picture = Wait-Line 'first picture' $app
      $list = Wait-Line 'list on screen' $app
      Start-Sleep 2
      Stop-Process -Id $app.Id -Force; $app.WaitForExit()
      Start-Sleep -Milliseconds 700
      if ($i -gt 0) { [pscustomobject]@{ picture = $picture; list = $list; load = (Load) } }
    }
    $result.runs = $starts
    $result.pictureMedianMs = Median $starts.picture
    $result.pictureWorstMs = ($starts.picture | Measure-Object -Maximum).Maximum
    $result.listMedianMs = Median $starts.list
    $result.listWorstMs = ($starts.list | Measure-Object -Maximum).Maximum
  }
  else {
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
catch { $result.error = "$_" }
finally {
  if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
  if ($pm -and -not $pm.WaitForExit(15000)) { Stop-Process -Id $pm.Id -Force }
  if (-not $srv.HasExited) { Stop-Process -Id $srv.Id -Force }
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
    $waits = @(Get-Content "$Work\server.txt" | Where-Object { $_ -like 'sent *' } | ForEach-Object {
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
