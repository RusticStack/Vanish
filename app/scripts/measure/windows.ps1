# Run from the repository root. Each child process gets an isolated folder and
# replaces PATH and the home directory. No two applications run side by side.
param(
  [Parameter(Mandatory)][string]$Folder,
  [switch]$Compare
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/metrics.ps1"

function Find-MeasuredApp([string]$Package, [string]$Prefix) {
  $files = @(Get-ChildItem -LiteralPath "$Folder/$Package/Vanish Measure" -File -Filter '*.exe')
  if ($files.Count -ne 1) { throw "Expected one packaged app in $Package" }
  $build = Get-Content -Raw -LiteralPath "$Folder/results/$Package.json" | ConvertFrom-Json
  if ($build.commit -notmatch '^[0-9a-f]{40}$') { throw "Missing commit in $Package" }
  $hash = (Get-FileHash -LiteralPath $files[0].FullName).Hash
  [pscustomobject]@{ Prefix = $Prefix; Exe = $files[0].FullName; Commit = $build.commit; Sha256 = $hash; PackageMs = $build.packageMs }
}

$builds = @(Find-MeasuredApp 'package' '')
if ($Compare) {
  $builds += Find-MeasuredApp 'before' 'before-'
  if ($builds[0].Sha256 -eq $builds[1].Sha256 -or $builds[0].Commit -eq $builds[1].Commit) {
    throw 'The two builds are identical'
  }
}
$server = (Get-Item -LiteralPath 'rust/target/release/examples/fake_server.exe').FullName
$serverCommit = git rev-parse HEAD
if ($LASTEXITCODE -ne 0 -or $serverCommit -cne $builds[0].Commit) { throw 'Fixture checkout does not match the selected app' }
$out = Get-Item -LiteralPath "$Folder/results"
@{
  apps = @($builds | Select-Object Prefix, Commit, Sha256)
  server = @{ commit = $serverCommit; sha256 = (Get-FileHash -LiteralPath $server).Hash }
} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$out/identities.json"
$failed = @()
$launches = @{}
foreach ($run in Get-MeasurementRuns $builds) {
  $name = $run.name
  $build = $run.build
  $options = $run.options
  $work = "$Folder/profile-$name"
  $json = pwsh -NoProfile -File "$PSScriptRoot/run.ps1" -Exe $build.Exe -Commit $build.Commit -Server $server -Work $work @options
  $json | Set-Content -LiteralPath "$out/$name.json"
  $json
  $report = if ($json) { $json | ConvertFrom-Json }
  if ($LASTEXITCODE -ne 0 -or !$report -or $report.error) {
    $failed += $name
    Get-ChildItem -LiteralPath $work -Recurse -Filter vanish.log | Select-Object -Last 1 | Get-Content -Tail 30
  } elseif ($report.scenario -eq 'startup') {
    $launches[$build.Prefix + $report.startupCase] += @($report.runs)
  }
}
if ($failed) { throw "Measurement failed for $failed" }

$summary = foreach ($build in $builds) {
  $row = [ordered]@{ commit = $build.Commit; packageMs = $build.PackageMs }
  foreach ($case in 'cold', 'warm', 'disconnected', 'recovering') {
    $starts = $launches[$build.Prefix + $case]
    if ($starts.Count -ne 30) { throw "Expected 30 starts for $case in $($build.Commit)" }
    $row[$case] = Get-StartupStats $starts
  }
  $row
}
ConvertTo-Json -InputObject @($summary) -Depth 5 | Tee-Object -FilePath "$out/summary.json"
