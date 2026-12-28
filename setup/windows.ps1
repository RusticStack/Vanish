# Adds this Windows PC to your Vanish: Git, Tailscale, Vanish, and its server, which starts when you
# sign in to Windows. Run again, it updates Vanish and adds what is missing.
#   irm https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/windows.ps1 | iex
# With options:
#   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/RusticStack/Vanish/main/setup/windows.ps1))) -WithoutTailscale -Yes
# -Compact fetches Linux servers on demand. -Offline keeps both with the desktop.
& {
  param([switch] $WithoutTailscale, [switch] $Yes, [switch] $Compact, [switch] $Offline)
  $ErrorActionPreference = 'Stop'
  # The progress bar makes downloads many times slower in Windows PowerShell.
  $ProgressPreference = 'SilentlyContinue'

  $releases = 'https://github.com/RusticStack/Vanish/releases'
  # The installer lets a person choose another folder, and stays with it.
  $known = Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction Ignore | Where-Object DisplayName -eq 'Vanish'
  $folder = if ($known.InstallLocation) { $known.InstallLocation.TrimEnd('\') } else { "$env:LOCALAPPDATA\Programs\Vanish" }
  $vanish = "$folder\server\vanish.exe"
  $work = Join-Path $env:TEMP "vanish-setup-$PID"

  # Its installer does not always do this.
  $env:Path += ";$env:ProgramFiles\Tailscale"
  function Test-Program($Name) { [bool](Get-Command $Name -CommandType Application -ErrorAction Ignore) }

  # What a program says, errors too. Windows PowerShell would take those for errors of this script.
  function Read-Program([scriptblock] $Call) {
    $ErrorActionPreference = 'Continue'
    (& $Call 2>&1 | ForEach-Object { "$_" }) -join ' '
  }

  function Test-SignedIn {
    if (-not (Test-Program tailscale)) { return $false }
    $null = Read-Program { tailscale status }
    $LASTEXITCODE -eq 0
  }

  # winget changes the PATH only of windows that are opened later.
  function Install-Program($Name, $Id) {
    winget install --exact --id $Id --source winget
    $keys = 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment', 'HKCU:\Environment'
    $env:Path = (@($env:Path) + ($keys | ForEach-Object { (Get-ItemProperty $_).Path })) -join ';'
    if (-not (Test-Program $Name)) { throw "winget did not install $Id. Try again, or install it yourself and run this again." }
  }

  # Puts the newest version in place, or says why not. What was there stays then.
  function Install-Vanish {
    Write-Host "`nDownloading Vanish $newest ..."
    $setup = Join-Path $work $file
    Invoke-WebRequest "$releases/download/vanish-$newest/$file" -OutFile $setup -UseBasicParsing
    if ((Get-FileHash $setup -Algorithm SHA256).Hash -ne $sum) { throw 'What arrived is not the file of the release: its checksum is another one.' }
    if ($installed) {
      if (Get-Process Vanish -ErrorAction Ignore | Where-Object Path -eq "$folder\Vanish.exe") { throw 'It is open. Close it first.' }
      # A restart is refused while agents work. The installer would just end them.
      $null = Read-Program { & $vanish service install }
      $said = Read-Program { & $vanish service restart }
      if ($LASTEXITCODE) { throw ($said -replace ' Wait for them, or pass --force.*') }
    }
    $run = Start-Process $setup '/SILENT /SUPPRESSMSGBOXES /NORESTART' -WindowStyle Hidden -Wait -PassThru
    if ($run.ExitCode) { throw "Its installer ended with code $($run.ExitCode)." }
  }

  try {
    # What cannot work is said before anything changes.
    $same = 'Nothing was changed.'
    if ($env:OS -ne 'Windows_NT') { throw "This is the setup for Windows. Linux has its own, linux.sh. $same" }
    if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw "Vanish for Windows has a program for x64 only, and this is $env:PROCESSOR_ARCHITECTURE. $same" }
    # Its server restarts, and takes its terminals and this script with it.
    if ($env:TERM_PROGRAM -eq 'vanish') { throw "This is a terminal of Vanish, which an update would end halfway. Run this in another one. $same" }

    $null = New-Item $work -ItemType Directory -Force
    try {
      Invoke-WebRequest "$releases/latest/download/SHA256SUMS" -OutFile "$work\SHA256SUMS" -UseBasicParsing
    } catch {
      if ($_.Exception.Response) { throw "GitHub has no release of Vanish yet, so there is nothing to install. $same" }
      throw "GitHub cannot be reached. Look at the network of this computer and try again. $same"
    }
    if ($Compact -and $Offline) { throw "Choose -Compact or -Offline. $same" }
    $hasCompact = Test-Path -LiteralPath "$folder\server\deployment"
    $prefix = if ($Compact -or (-not $Offline -and $hasCompact)) { 'VanishDesktop' } else { 'Vanish' }
    $line = @(Select-String "^([0-9a-f]{64})  $prefix-([0-9]+\.[0-9]+\.[0-9]+)-setup\.exe$" "$work\SHA256SUMS")
    if ($line.Count -ne 1) { throw "The newest release of Vanish has no $prefix installer for Windows. $same" }
    $sum = $line[0].Matches[0].Groups[1].Value
    $newest = $line[0].Matches[0].Groups[2].Value
    $file = "$prefix-$newest-setup.exe"

    $installed = try { & $vanish --version } catch { $null }
    # An older version could not read the chats of a newer one.
    $switching = $installed -eq $newest -and $hasCompact -ne ($prefix -eq 'VanishDesktop')
    $isOld = -not $installed -or [version] $installed -lt [version] $newest -or $switching
    $needs = @()
    if (-not (Test-Program git)) { $needs += 'Git' }
    if (-not $WithoutTailscale -and -not (Test-Program tailscale)) { $needs += 'Tailscale' }
    if ($needs -and -not (Test-Program winget)) { throw "winget is missing. Get 'App Installer' from the Microsoft Store, or install $($needs -join ' and ') yourself. $same" }

    Write-Host "`nThis adds $env:COMPUTERNAME to your Vanish, for the account $($env:USERNAME):`n"
    if ($needs) { Write-Host "  - install $($needs -join ' and ') with winget. Windows may ask for an administrator" }
    if (-not $WithoutTailscale -and -not (Test-SignedIn)) { Write-Host '  - sign in to Tailscale, in your browser' }
    if (-not $isOld) { Write-Host "  - Vanish $installed is there and up to date" }
    elseif ($installed) { Write-Host "  - update Vanish $installed to $newest, unless an agent works here" }
    else { Write-Host "  - install Vanish $newest" }
    Write-Host "  - start its server when you sign in to Windows`n"
    if (-not $Yes) {
      if ([Console]::IsInputRedirected) { throw "Nobody can answer here. The option -Yes does it. $same" }
      if ((Read-Host 'Go on? [Y/n]') -notmatch '^(y.*)?$') { throw $same }
    }

    if ($needs -contains 'Git') { Install-Program git Git.Git }
    if ($needs -contains 'Tailscale') { Install-Program tailscale Tailscale.Tailscale }
    $kept = $null
    if ($isOld) {
      try { Install-Vanish } catch {
        if (-not $installed) { throw "Vanish was not installed. $($_.Exception.Message)" }
        $kept = $_.Exception.Message
      }
    }
    & $vanish service install
    if ($LASTEXITCODE) { throw 'Vanish is installed, but its server does not start with this computer. Run this again once the reason above is gone.' }

    $name = (& $vanish environment name) -replace ' \(the computer.*'
    if ($kept) { Write-Host "`nVanish stays at ${installed}: $kept`nRun this again later for $newest." }
    if ($WithoutTailscale -and -not (Test-SignedIn)) {
      Write-Host "`nWithout Tailscale your other computers do not find this one."
      return
    }
    Write-Host "`nIn Vanish on your main PC, turn on `"$name`":`n  Settings > Environments > Your other computers"
    Write-Host "`nEverything else is done from there, with $name chosen:"
    Write-Host '  - Settings > Providers installs Claude Code, Codex and Antigravity and signs in.'
    Write-Host '  - Add project adds or clones your projects.'
    Write-Host '  - Update shows there when a new version of Vanish is out.'

    # Last, because it waits for a person, and Ctrl+C ends all of this. The server notices it by itself.
    if (-not (Test-SignedIn) -and -not [Console]::IsInputRedirected) {
      Write-Host "`nBefore that, sign in to Tailscale here, with the same user as on your other`ncomputers. It shows an address to open:"
      tailscale up
    }
    if (-not (Test-SignedIn)) { Write-Host "`nStill to do here: tailscale up" }
  } catch {
    Write-Host "`n$($_.Exception.Message)" -ForegroundColor Red
    if ($Yes) { throw 'Vanish was not set up.' }
  } finally {
    Remove-Item $work -Recurse -Force -ErrorAction Ignore
  }
} @args
