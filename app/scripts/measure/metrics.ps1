# Get-Content -Raw can yield several chunks while the app appends to the file.
# A timestamp is meaningful only when the line, including its terminator, is complete.
function Get-LogTime($chunks, $text, [DateTimeOffset]$start) {
  $entry = '(?m)^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z) ' + [regex]::Escape($text) + '(?: [^\r\n]*)?\r?\n'
  $row = [regex]::Match(($chunks -join ''), $entry)
  if ($row.Success) {
    $at = [DateTimeOffset]::Parse($row.Groups[1].Value, [Globalization.CultureInfo]::InvariantCulture)
    [math]::Round(($at - $start).TotalMilliseconds)
  }
}

function Get-SessionMarker($chunks, $commit, $recovering) {
  $lines = $chunks -join ''
  if (($lines -match 'the last run ended without a normal end') -ne $recovering) {
    throw 'unexpected crash recovery state'
  }
  if ($lines -notmatch 'session marker (\d+) us, measurement build ([0-9a-f]{40})\r?\n') {
    throw 'session marker timing or build identity missing'
  }
  if ($commit -and $Matches[2] -cne $commit) { throw "expected build $commit, started $($Matches[2])" }
  [long]$Matches[1]
}

function Get-Median($values) {
  $s = @($values | Sort-Object)
  ($s[[math]::Floor(($s.Count - 1) / 2)] + $s[[math]::Ceiling(($s.Count - 1) / 2)]) / 2
}

# Combine the individual launches, not the medians of the alternating groups.
function Get-StartupStats($starts) {
  $stats = [ordered]@{ count = $starts.Count }
  foreach ($metric in 'picture', 'list', 'message', 'input', 'live') {
    if ($metric -eq 'live' -and $null -eq $starts[0].live) { continue }
    $values = $starts.$metric
    $stats["${metric}MedianMs"] = Get-Median $values
    $stats["${metric}BestMs"] = ($values | Measure-Object -Minimum).Minimum
    $stats["${metric}WorstMs"] = ($values | Measure-Object -Maximum).Maximum
  }
  $stats.markerMedianUs = Get-Median $starts.markerUs
  $stats.appPeakWorkingSetMB = ($starts.app.peakWorkingSetMB | Measure-Object -Maximum).Maximum
  if ($starts[0].server) {
    $stats.serverPeakWorkingSetMB = ($starts.server.peakWorkingSetMB | Measure-Object -Maximum).Maximum
  }
  $stats
}

function Get-SeedSequence($directory) {
  foreach ($name in 'config.json', 'shell.json', 't-thread-0.json') {
    if (!(Test-Path -LiteralPath "$directory/$name")) { return }
  }
  $shell = Get-Content -LiteralPath "$directory/shell.json" -Raw | ConvertFrom-Json
  $row = $shell.threads | Where-Object { $_.id -ceq 'thread-0' }
  if ($row.title -cne 'Launch 0' -or [long]$shell.sequence -le 0) { throw 'incomplete cached list' }
  $chat = Get-Content -LiteralPath "$directory/t-thread-0.json" -Raw | ConvertFrom-Json
  # The older cache stores the same messages under projection.
  $records = if ($chat.records) { $chat.records } else { $chat.projection }
  $message = $records.messages | Where-Object { $_.id -eq '1e319acb-d1af-455b-8abc-ebe24b1e95ac' }
  if ($records.thread.id -cne 'thread-0' -or $records.thread.title -cne 'Launch 0' -or
      $message.text -cne 'Show me what you can do' -or [long]$chat.sequence -le 0) {
    throw 'the seed lacks the recorded chat, message or resume cursor'
  }
  [long]$chat.sequence
}

function Get-CpuReading($process) {
  $process.Refresh()
  [pscustomobject]@{
    cpu = $process.TotalProcessorTime.TotalSeconds
    at = [Diagnostics.Stopwatch]::GetTimestamp() / [Diagnostics.Stopwatch]::Frequency
  }
}

function Get-WindowUse($before, $after) {
  $seconds = $after.at - $before.at
  $cpu = $after.cpu - $before.cpu
  if ($seconds -le 0 -or $cpu -lt 0) { throw 'invalid process window' }
  [pscustomobject]@{
    seconds = [math]::Round($seconds, 3)
    cpuSeconds = [math]::Round($cpu, 3)
    cpuPercentOfOneCore = [math]::Round($cpu / $seconds * 100, 2)
  }
}

function Read-ServerLine($process) {
  $line = $process.StandardOutput.ReadLineAsync()
  if (!$line.Wait(20000) -or $null -eq $line.Result) { throw 'the invented server did not answer' }
  $line.Result
}

function Read-Workload($process, $sentAt) {
  $process.StandardInput.WriteLine('sample')
  $process.StandardInput.Flush()
  $clock = [Diagnostics.Stopwatch]::StartNew()
  do {
    $line = Read-ServerLine $process
    if ($line -match '^sent (\d+)$') { $sentAt.Add([long]$Matches[1]) }
    elseif ($line -match '^workload (.+)$') { return $Matches[1] | ConvertFrom-Json }
    else { throw "unexpected fixture output $line" }
  } while ($clock.Elapsed.TotalSeconds -lt 20)
  throw 'missing workload counters from the invented server'
}

function Get-StreamCounts($before, $after, $writers, $rate) {
  if ($before.delivered.Count -ne $writers -or $after.delivered.Count -ne $writers) {
    throw 'wrong number of fixture writers'
  }
  $made = $after.piecesPerWriter - $before.piecesPerWriter
  $sent = @(for ($i = 0; $i -lt $writers; $i++) {
    $count = $after.delivered[$i] - $before.delivered[$i]
    if ($count -lt 0) { throw 'a fixture stream counter went backwards' }
    $count
  })
  if ($writers -and ($made -le 0 -or !$sent[0])) { throw 'no stream reached the open chat during the sample' }
  [pscustomobject]@{
    writers = $writers
    requestedPiecesPerSecond = if ($writers) { $rate } else { 0 }
    piecesPerWriter = $made
    activeStreams = @($sent | Where-Object { $_ -gt 0 }).Count
    delivered = $sent
  }
}

function Get-MeasurementRuns($builds) {
  $paired = $builds.Count -eq 2
  $first = 0
  foreach ($case in 'cold', 'warm', 'disconnected', 'recovering', 'idle', 'stream', 'idle-small',
                    'short', 'long', 'short-stream', 'long-stream', 'short-burst', 'long-burst') {
    # Independent 30-second samples. In a pair each build goes first twice.
    $batches = 4
    if ($case -in 'idle', 'stream') { $options = @('-Scenario', $case) }
    elseif ($case -eq 'idle-small') { $options = @('-Scenario', 'idle', '-Threads', '10') }
    elseif ($case -match '^(short|long)') {
      $batches = 1
      $options = @('-Scenario', 'typing')
      if ($case -like 'long*') { $options += '-LongDraft' }
      if ($case -like '*-*') { $options += @('-Streams', '3') }
      if ($case -like '*-burst') { $options += @('-PiecesPerSecond', '200') }
    } else {
      # Six groups of five give each version three chances to go first.
      $batches = if ($paired) { 6 } else { 1 }
      $options = @('-Scenario', 'startup', '-StartupCase', $case, '-Runs', (30 / $batches), '-NormalStart')
    }
    foreach ($batch in 1..$batches) {
      for ($i = 0; $i -lt $builds.Count; $i++) {
        $build = $builds[($first + $i) % $builds.Count]
        $name = $build.Prefix + $case
        if ($batches -gt 1) { $name += "-$batch" }
        [pscustomobject]@{ name = $name; build = $build; options = $options }
      }
      if ($paired) { $first = 1 - $first }
    }
  }
}
