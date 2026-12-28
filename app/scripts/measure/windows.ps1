# Run from the repository root. Each child process gets an isolated folder and
# replaces PATH and the home directory. No two applications run side by side.
param(
  [Parameter(Mandatory)][string]$Folder,
  [switch]$Compare
)
$ErrorActionPreference = 'Stop'

function Find-MeasuredApp([string]$Package) {
  $files = @(Get-ChildItem -LiteralPath "$Folder/$Package/Vanish Measure" -File -Filter '*.exe')
  if ($files.Count -ne 1) { throw "Expected one packaged app in $Package" }
  $files[0].FullName
}

$builds = @(@{ Prefix = ''; Exe = Find-MeasuredApp 'package' })
if ($Compare) {
  $builds += @{ Prefix = 'before-'; Exe = Find-MeasuredApp 'before' }
  if ((Get-FileHash -LiteralPath $builds[0].Exe).Hash -eq (Get-FileHash -LiteralPath $builds[1].Exe).Hash) {
    throw 'The two executables are identical'
  }
}
$server = (Get-Item -LiteralPath 'rust/target/release/examples/fake_server.exe').FullName
$out = New-Item -ItemType Directory -Path "$Folder/results"
$failed = @()
foreach ($case in 'cold', 'warm', 'disconnected', 'recovering', 'idle', 'stream', 'idle-small',
                  'short', 'long', 'short-stream', 'long-stream', 'short-burst', 'long-burst') {
  $batches = 1
  if ($case -in 'idle', 'stream') { $options = @('-Scenario', $case) }
  elseif ($case -eq 'idle-small') { $options = @('-Scenario', 'idle', '-Threads', '10') }
  elseif ($case -match '^(short|long)') {
    $options = @('-Scenario', 'typing')
    if ($case -like 'long*') { $options += '-LongDraft' }
    if ($case -like '*-*') { $options += @('-Streams', '3') }
    if ($case -like '*-burst') { $options += @('-PiecesPerSecond', '200') }
  } else {
    # Six groups of five give each version three chances to go first.
    if ($Compare) { $batches = 6 }
    $options = @('-Scenario', 'startup', '-StartupCase', $case, '-Runs', (30 / $batches), '-NormalStart')
  }
  foreach ($batch in 1..$batches) {
    foreach ($build in $builds) {
      $name = $build.Prefix + $case
      if ($batches -gt 1) { $name += "-$batch" }
      $work = "$Folder/profile-$name"
      $json = pwsh -NoProfile -File "$PSScriptRoot/run.ps1" -Exe $build.Exe -Server $server -Work $work @options
      $json | Set-Content -LiteralPath "$out/$name.json"
      $json
      if ($LASTEXITCODE -ne 0 -or !$json -or ($json | ConvertFrom-Json).error) {
        $failed += $name
        Get-ChildItem -LiteralPath $work -Recurse -Filter vanish.log | Select-Object -Last 1 | Get-Content -Tail 30
      }
    }
    if ($Compare) { [array]::Reverse($builds) }
  }
}
if ($failed) { throw "Measurement failed for $failed" }
