# No packages, servers, sleeps or installed test modules.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/metrics.ps1"
foreach ($file in 'run.ps1', 'windows.ps1') {
  $null = [scriptblock]::Create((Get-Content -Raw -LiteralPath "$PSScriptRoot/$file"))
}

function Assert-Rejected([scriptblock]$test, $reason) {
  try { $null = & $test }
  catch { if ("$_" -like "*$reason*") { return }; throw }
  throw "Expected rejection for $reason"
}

$start = [DateTimeOffset]'2026-03-01T22:00:00.001Z'
$prefix = "other entry`n2026-03-01T22:00:00.014Z "
$line = $prefix + "list on screen extra`r`n"
for ($i = 0; $i -lt $line.Length; $i++) {
  $left = $line.Substring(0, $i)
  $right = $line.Substring($i)
  if ($null -ne (Get-LogTime $left 'list on screen' $start)) { throw "Read unfinished line at $i" }
  if ((Get-LogTime @($left, $right) 'list on screen' $start) -ne 13) { throw "Lost a split line at $i" }
}
foreach ($invalid in @($null, 'list on screen', ($prefix + "list on screenish`n"), ($prefix + "other list on screen`n"))) {
  if ($null -ne (Get-LogTime $invalid 'list on screen' $start)) { throw 'Matched a different log entry' }
}
$zero = "2026-03-01T22:00:00.001Z list on screen`n"
if ((Get-LogTime @($zero, $line) 'list on screen' $start) -ne 0) { throw 'Lost the first, zero-time entry' }

$commit = 'f' * 40
$marker = "start of version 1, process 9, session marker 23 us, measurement build $commit`n"
if ((Get-SessionMarker $marker $commit $false) -ne 23) { throw 'Wrong session time' }
Assert-Rejected { Get-SessionMarker $marker ('a' * 40) $false } 'expected build'
Assert-Rejected { Get-SessionMarker $marker $commit $true } 'crash recovery'
Assert-Rejected { Get-SessionMarker $marker.TrimEnd() $commit $false } 'identity missing'

$launches = @{}
foreach ($group in 1..6) {
  $launches['warm'] += @(foreach ($i in 1..5) {
    $value = 5 * ($group - 1) + $i
    [pscustomobject]@{
      picture = $value; list = 10; message = 11; input = 12; live = 13; markerUs = 99
      app = [ordered]@{ peakWorkingSetMB = $value + 50 }
      server = [ordered]@{ peakWorkingSetMB = $value + 10 }
    }
  })
}
$summary = [ordered]@{ scenario = 'startup' }
$summary += Get-StartupStats $launches['warm']
if ($summary.count -ne 30 -or $summary.pictureMedianMs -ne 15.5 -or $summary.appPeakWorkingSetMB -ne 80 -or
    $summary.serverPeakWorkingSetMB -ne 40) { throw 'Incorrect combined startup summary' }
$offline = $launches['warm'][0]
$offline.live = $offline.server = $null
$stats = Get-StartupStats @($offline)
if ($stats.liveMedianMs -or $stats.serverPeakWorkingSetMB -or $stats.messageMedianMs -ne 11) { throw 'Incorrect offline sample' }

$dir = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "Vanish seed $([guid]::NewGuid())")
try {
  '{"threads":[{"id":"thread-0","title":"Launch 0"}],"sequence":101}' | Set-Content -LiteralPath "$dir/shell.json"
  '{}' | Set-Content -LiteralPath "$dir/config.json"
  if ($null -ne (Get-SeedSequence $dir)) { throw 'A list alone was accepted as an open chat' }
  $records = @{
    thread = @{ id = 'thread-0'; title = 'Launch 0' }
    messages = @(@{ id = '1e319acb-d1af-455b-8abc-ebe24b1e95ac'; text = 'Show me what you can do' })
  }
  foreach ($format in 'projection', 'records') {
    @{ sequence = 101; $format = $records } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$dir/t-thread-0.json"
    if ((Get-SeedSequence $dir) -ne 101) { throw "Missing $format resume cursor" }
  }
  @{ sequence = 0; records = $records } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$dir/t-thread-0.json"
  Assert-Rejected { Get-SeedSequence $dir } 'resume cursor'
  $records.messages[0].text = 'stale'
  @{ sequence = 101; records = $records } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$dir/t-thread-0.json"
  Assert-Rejected { Get-SeedSequence $dir } 'message'
} finally {
  Remove-Item -LiteralPath "$dir/config.json", "$dir/shell.json", "$dir/t-thread-0.json" -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $dir
}

$before = @{ piecesPerWriter = 100; delivered = @(50, 9, 0) }
$pipe = @{
  StandardInput = [IO.StringWriter]::new()
  StandardOutput = [IO.StringReader]::new("sent 123`n" + 'workload {"piecesPerWriter":1000,"delivered":[950,9,0]}' + "`n")
}
$sentAt = [Collections.Generic.List[long]]::new()
$after = Read-Workload $pipe $sentAt
if ($pipe.StandardInput.ToString().Trim() -ne 'sample' -or $sentAt[0] -ne 123) { throw 'Lost a fixture event' }
Assert-Rejected { Read-Workload $pipe $sentAt } 'did not answer'
$counts = Get-StreamCounts $before $after 3 30
if ($counts.activeStreams -ne 1 -or $counts.piecesPerWriter -ne 900 -or $counts.delivered[0] -ne 900) {
  throw 'Confused fixture writers with active chat streams'
}
Assert-Rejected { Get-StreamCounts $before $before 3 30 } 'no stream'
Assert-Rejected { Get-StreamCounts $before $after 1 30 } 'wrong number'
$idle = @{ piecesPerWriter = 0; delivered = @() }
if ((Get-StreamCounts $idle $idle 0 30).activeStreams -ne 0) { throw 'Idle reported traffic' }
$use = Get-WindowUse @{ at = 1; cpu = 1 } @{ at = 32.25; cpu = 2.5 }
if ($use.cpuPercentOfOneCore -ne 4.8) { throw 'Used nominal instead of elapsed time' }

$current = @{ Prefix = '' }
$single = @(Get-MeasurementRuns @($current))
$paired = @(Get-MeasurementRuns @($current, @{ Prefix = 'before-' }))
if ($single.Count -ne 22 -or $paired.Count -ne 84) { throw 'Missing measurement cases' }
foreach ($runs in @($single, $paired)) {
  if (($runs.name | Sort-Object -Unique).Count -ne $runs.Count) { throw 'Reused profile or result file' }
}
foreach ($case in 'cold', 'warm', 'disconnected', 'recovering') {
  $singleCase = $single | Where-Object name -eq $case
  if ($singleCase.options -notcontains 30) { throw "Expected 30 starts for $case" }
  $pairs = @($paired | Where-Object name -match "^(before-)?$case-\d+$")
  if ($pairs.Count -ne 12 -or @($pairs | Where-Object { $_.options -notcontains 5 }).Count) {
    throw "Expected six groups of five starts per build for $case"
  }
}
foreach ($case in 'idle', 'idle-small', 'stream') {
  $pairs = @($paired | Where-Object name -match "^(before-)?$case-\d+$")
  $order = ($pairs | ForEach-Object { if ($_.build.Prefix) { 'B' } else { 'A' } }) -join ''
  if ($order -ne 'ABBAABBA') { throw "Unbalanced windows for $case" }
}
Write-Host 'Measurement checks passed.'
