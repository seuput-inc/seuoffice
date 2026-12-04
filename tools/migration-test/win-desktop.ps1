# The migration acceptance test of decision 0029 on Windows: a real desktop
# (by hand, docs/seuoffice/3단계-넘어가기-시험.md) or a runner
# (.github/workflows/seuoffice-migration.yml). One run is one path:
#
#   install the Electron release -From, open a mock document, seed data
#   (seed); point its updater at a local feed offering -To; update through
#   the app's own dialog (update); check the updated app shows the same data
#   (check); optionally update again to -Next from the new app.
#
# -Fault makes the update fail on purpose; the run then checks that the old
# Electron build still starts with its data:
#   kill-installer  end the installer a few seconds after it starts
#   block-start     the updated exe cannot start (execution denied on it once
#                   the installer has written it, as an application control
#                   policy or an antivirus block would)
#   lock-file       a file inside the old install stays open (no delete share,
#                   as an antivirus scan or a viewer holds it) for the whole
#                   update; the old version must stay installed and start,
#                   with no one answering the installer
#
#   win-desktop.ps1 -From v0.12.20 -To C:\b\SeuOffice-Setup-0.13.0.exe -ToVersion 0.13.0 `
#     [-Next C:\b\SeuOffice-Setup-0.13.1.exe -NextVersion 0.13.1] [-Fault none] -Out C:\mig\run1
#
# It installs and uninstalls SeuOffice for the current user. On a machine
# that already has it, it stops unless -Force (the data in %APPDATA%\seuoffice
# would be used and changed).
param(
  [Parameter(Mandatory)] [string]$From,
  [Parameter(Mandatory)] [string]$To,
  [Parameter(Mandatory)] [string]$ToVersion,
  [string]$Next,
  [string]$NextVersion,
  [string]$ToReceipt,
  [string]$NextReceipt,
  [string]$ToYml,
  [string]$NextYml,
  [ValidateSet('latest', 'stable')] [string]$Channel = 'latest',
  [ValidateSet('none', 'kill-installer', 'block-start', 'lock-file')] [string]$Fault = 'none',
  [Parameter(Mandatory)] [string]$Out,
  [int]$Port = 9229,
  [int]$FeedPort = 8765,
  [switch]$NoFeedRewrite,
  [switch]$Force
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
if (-not $env:RUNNER_TEMP -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Migration requires a GitHub-hosted runner and RUNNER_TEMP' }
$roaming = [Environment]::GetFolderPath('ApplicationData')
if (-not $roaming -or -not $env:APPDATA -or
    ([IO.Path]::GetFullPath($roaming).TrimEnd('\') -ine [IO.Path]::GetFullPath($env:APPDATA).TrimEnd('\'))) {
  throw 'BLOCKED: ambiguous default application data directory'
}
$ud = Join-Path $roaming 'seuoffice'
if ($NoFeedRewrite) {
  # Leave SEUOFFICE_USER_DATA unset in unmodified mode so Tauri uses its real
  # default WebView2 store (%LOCALAPPDATA%\com.seuput.seuoffice\EBWebView) rather
  # than diverting to a scratch subdirectory under $ud.
  [Environment]::SetEnvironmentVariable('SEUOFFICE_USER_DATA', $null, 'Process')
} else {
  $env:SEUOFFICE_USER_DATA = $ud
}
$result = [ordered]@{
  from = $From; to = $ToVersion; next = $NextVersion; channel = $Channel; fault = $Fault
  feedRewritten = $false
  resigned = $false
  originalChannelYmlUsed = $false
  channelYmlEvidence = [ordered]@{}
  unmodifiedCandidate = $false
  steps = @()
}
if ($ToReceipt) { $result.toReceipt = Get-Content -Raw $ToReceipt | ConvertFrom-Json }
if ($NextReceipt) { $result.nextReceipt = Get-Content -Raw $NextReceipt | ConvertFrom-Json }

function Step($name, $data) {
  $script:result.steps += [ordered]@{ step = $name; at = (Get-Date).ToString('o'); data = $data }
  Write-Host "== $name"
}
function Save {
  $path = Join-Path $Out 'result.json'
  $script:result | ConvertTo-Json -Depth 10 | Set-Content -Encoding utf8 -LiteralPath $path -ErrorAction Stop
  # read it back: evidence that cannot be parsed is not evidence
  $null = Get-Content -Raw -LiteralPath $path -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
}
function Fail($message) {
  $script:result.failure = $message
  Save
  throw $message
}
function ProbeFailure($message, $candidate) {
  if ($candidate -and (AppProcesses)) {
    try { $null = Invoke-WebRequest -Uri "http://127.0.0.1:$Port/json/list" -TimeoutSec 5 }
    catch {
      $script:result.blocked = 'Candidate CDP endpoint unavailable; a test-only isolated real-page control seam is required for these exact candidate bytes'
      Fail "$message. $($script:result.blocked)"
    }
  }
  Fail $message
}
function Probe([string[]]$arguments) {
  & node (Join-Path $here 'probe.mjs') @arguments --port $Port
  if ($LASTEXITCODE -ne 0) { ProbeFailure "probe $($arguments[0]) failed" ($arguments[0] -eq 'check' -and $Fault -eq 'none' -and [bool]$ToReceipt) }
}
function InstallDir {
  # the key does not exist on a machine that never installed an app per user
  $entry = Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
    Where-Object { (Get-ItemProperty $_.PSPath).DisplayName -like 'SeuOffice*' } | Select-Object -First 1
  if ($entry) {
    # electron-builder keeps the folder under HKCU\Software\<its key>
    $dir = (Get-ItemProperty "HKCU:\Software\$($entry.PSChildName)" -ErrorAction SilentlyContinue).InstallLocation
    if ($dir) { return $dir }
    # Tauri in its own Uninstall key, quoted; a fresh Tauri install is in
    # %LOCALAPPDATA%\SeuOffice, one over an Electron install in that one's folder
    $dir = (Get-ItemProperty $entry.PSPath -ErrorAction SilentlyContinue).InstallLocation
    if ($dir) { return $dir.Trim('"') }
  }
  Join-Path $env:LOCALAPPDATA 'Programs\SeuOffice'
}
# electron or tauri: the shell of the release installed from -From. A Tauri
# release (0.13.0 on) has no DevTools port and is driven through its UI.
function OriginShell {
  if (Test-Path -LiteralPath (Join-Path (InstallDir) 'resources\app.asar') -PathType Leaf) { 'electron' } else { 'tauri' }
}
function ReleaseVersion([string]$windowsVersion) {
  # Electron stamps x.y.z.0 and Tauri x.y.z; only that fourth 0 goes, so 0.13.0 stays 0.13.0
  $windowsVersion -replace '^(\d+\.\d+\.\d+)\.0$', '$1'
}
function UninstallKeyMatches([string]$expectedVersion) {
  $entries = @(Get-ChildItem 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
    Where-Object { (Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue).DisplayName -like 'SeuOffice*' })
  if ($entries.Count -ne 1) { return $false }
  $props = Get-ItemProperty $entries[0].PSPath -ErrorAction SilentlyContinue
  if (-not $props -or (ReleaseVersion $props.DisplayVersion) -ne $expectedVersion) { return $false }
  return $true
}
function Exe { Join-Path (InstallDir) 'SeuOffice.exe' }
function ExeVersion {
  $exe = Exe
  if (Test-Path $exe) { ReleaseVersion (Get-Item $exe).VersionInfo.ProductVersion } else { $null }
}
# The image path of a listed process, read once: a process can exit between
# two reads, and reading the image of one that has gone can throw. $null when
# the image cannot be read.
function ProcessImagePath($proc) {
  try { $proc.Path } catch { $null }
}
# The processes running from inside the install folder. The folder is matched
# with its separator: a Tauri install in %LOCALAPPDATA%\SeuOffice is also the
# start of %LOCALAPPDATA%\seuoffice-updater, where the update installer runs,
# and of SeuOffice.previous (G6 run 47138622386).
function AppProcesses {
  $dir = (InstallDir).TrimEnd('\') + '\'
  foreach ($proc in Get-Process) {
    $path = ProcessImagePath $proc
    if ($path -and $path.StartsWith($dir, 'OrdinalIgnoreCase')) { $proc }
  }
}
function StopApp {
  # a process that exits before its window is asked to close is already done
  AppProcesses | ForEach-Object { try { $null = $_.CloseMainWindow() } catch { } }
  for ($i = 0; $i -lt 20 -and (AppProcesses); $i++) { Start-Sleep 1 }
  AppProcesses | Stop-Process -Force
  Start-Sleep 2
}
$script:secretsDir = Join-Path $env:RUNNER_TEMP "g6-secrets-$PID"
$script:workDir = Join-Path $env:RUNNER_TEMP "g6-work-$PID"
$script:webviewStatePaths = @(
  (Join-Path $env:LOCALAPPDATA 'com.seuput.seuoffice'),
  (Join-Path $env:LOCALAPPDATA 'SeuOffice\EBWebView'),
  (Join-Path $roaming 'com.seuput.seuoffice')
)
$script:proxyCaPem = $null
$script:proxyCaThumbprint = $null
$script:proxyServerCert = $null
$script:proxyServerKey = $null

# The parent link and start time (UTC) of every running process. Windows
# keeps the parent PID on a child after its parent exits, so children of an
# exited member are found too.
function Get-ProcessParentMap {
  if ($IsWindows) {
    Get-CimInstance -ClassName Win32_Process -Property ProcessId, ParentProcessId, CreationDate -ErrorAction Stop |
      ForEach-Object {
        $started = if ($_.CreationDate) { ([datetime]$_.CreationDate).ToUniversalTime() } else { $null }
        [pscustomobject]@{ Id = [int]$_.ProcessId; ParentId = [int]$_.ParentProcessId; Started = $started }
      }
    return
  }
  # Exited processes waiting to be reaped are left out, as Windows lists none.
  $rows = & env LC_ALL=C ps -A -o pid= -o ppid= -o stat= -o lstart=
  if ($LASTEXITCODE -ne 0) { throw "ps exited $LASTEXITCODE while listing processes" }
  foreach ($row in $rows) {
    $fields = -split $row
    if ($fields.Count -ne 8 -or $fields[2].StartsWith('Z')) { continue }
    $started = [datetime]::ParseExact(($fields[4..7] -join ' '), 'MMM d HH:mm:ss yyyy',
      [Globalization.CultureInfo]::InvariantCulture, [Globalization.DateTimeStyles]::AssumeLocal).ToUniversalTime()
    [pscustomobject]@{ Id = [int]$fields[0]; ParentId = [int]$fields[1]; Started = $started }
  }
}

# A process and every process it started, each held by a Process object so a
# member that exits keeps its PID from being reused while the tree is alive.
function New-ProcessTree([System.Diagnostics.Process]$root) {
  $started = $null
  try { $started = $root.StartTime } catch [System.InvalidOperationException] { }
  # Keyed by PID; an ordered dictionary would read an int key as a position.
  $tree = @{ Root = $root; Members = @{}; Tolerance = [TimeSpan]::FromSeconds(3) }
  $tree.Members[$root.Id] = @{ Process = $root; Started = $started }
  Update-ProcessTree $tree
  return $tree
}

# Adds processes whose parent is a member. A process that started before its
# supposed parent is an unrelated one holding a recycled PID and is skipped.
function Update-ProcessTree($tree) {
  $links = @(Get-ProcessParentMap)
  do {
    $added = $false
    foreach ($link in $links) {
      if ($tree.Members.Contains($link.Id) -or -not $tree.Members.Contains($link.ParentId)) { continue }
      $parent = $tree.Members[$link.ParentId]
      if ($null -eq $parent.Started) { continue }
      try {
        $child = [System.Diagnostics.Process]::GetProcessById($link.Id)
        $null = $child.Handle
        $started = $child.StartTime
      } catch {
        # The process ended after the listing; anything else is a real error.
        $inner = $_.Exception.InnerException
        if ($inner -is [System.ArgumentException] -or $inner -is [System.InvalidOperationException]) { continue }
        throw
      }
      # Only the listed process itself, started no earlier than its parent: a
      # process that took the PID since the listing, or an earlier holder's
      # child, is not a member.
      $opened = [pscustomobject]@{ Id = $link.Id; Started = $started.ToUniversalTime() }
      if ($null -eq $link.Started -or -not (Test-SameProcess $opened $link $tree.Tolerance) -or $started -lt $parent.Started) {
        $child.Dispose()
        continue
      }
      $tree.Members[$link.Id] = @{ Process = $child; Started = $started }
      $added = $true
    }
  } while ($added)
}

# Releases the members the tree opened. The root belongs to the caller.
function Close-ProcessTree($tree) {
  if (-not $tree) { return }
  foreach ($member in @($tree.Members.Values)) {
    if (-not [object]::ReferenceEquals($member.Process, $tree.Root)) { $member.Process.Dispose() }
  }
}

# Kill a tracked process tree, then confirm that none of its members is still
# running. Only a tree tracked while its root ran holds the children that
# outlived their parent, so a bare process is refused. Members that are still
# running are named.
function Stop-ProcessTree([hashtable]$tree, [int]$timeoutMs = 15000) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $killErrors = [System.Collections.Generic.List[string]]::new()
  do {
    # A member can start a child just before it is killed: look again
    # until a pass finds no new member.
    $before = $tree.Members.Count
    foreach ($member in @($tree.Members.Values)) {
      if ($member.Process.HasExited) { continue }
      try { $member.Process.Kill($true) } catch { $killErrors.Add("$($member.Process.Id): $($_.Exception.Message)") }
    }
    foreach ($member in @($tree.Members.Values)) {
      $remaining = [Math]::Max(0, $timeoutMs - [int]$clock.ElapsedMilliseconds)
      $null = $member.Process.WaitForExit($remaining)
    }
    Update-ProcessTree $tree
  } while ($tree.Members.Count -gt $before -and $clock.ElapsedMilliseconds -lt $timeoutMs)
  $survivors = @($tree.Members.Values | Where-Object { -not $_.Process.HasExited } | ForEach-Object { $_.Process.Id })
  if ($survivors.Count -gt 0) {
    $detail = if ($killErrors.Count -gt 0) { " (kill errors: $($killErrors -join '; '))" } else { '' }
    throw "processes $($survivors -join ', ') in the tree of process $($tree.Root.Id) are still running after the tree was killed$detail"
  }
}

# Kills a process tree on a failure path and describes the outcome for the
# failure message, so the original failure is still the one reported.
function Stop-ProcessTreeStatus([hashtable]$tree) {
  try {
    Stop-ProcessTree $tree
    return 'process tree killed'
  } catch {
    return "process tree kill failed: $($_.Exception.Message)"
  }
}

# Wait with a deadline. On timeout the whole process tree is killed and the
# run fails, so a hung child can never stall the job until the runner limit.
function Wait-ProcessExitBounded([System.Diagnostics.Process]$proc, [int]$timeoutMs, [string]$label) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $tree = New-ProcessTree $proc
  try {
    while ($true) {
      $remaining = $timeoutMs - [int]$clock.ElapsedMilliseconds
      if ($remaining -le 0) { break }
      if ($proc.WaitForExit([Math]::Min(250, $remaining))) { return }
      Update-ProcessTree $tree
    }
    $killed = Stop-ProcessTreeStatus $tree
    Fail "timed out after ${timeoutMs}ms waiting for $label ($killed)"
  } finally {
    Close-ProcessTree $tree
  }
}

# A process is named by its PID and start time (UTC) together, never by its
# PID alone: Windows hands the PID of an exited process to the next one. Two
# observations name the same process when the PIDs match, the start times are
# within the tolerance and, where both carry one, the parent PIDs match
# (Windows never changes a process's parent PID). An observation without a
# start time cannot name a process, so comparing it fails.
function Test-SameProcess($a, $b, [TimeSpan]$tolerance) {
  if ([int]$a.Id -ne [int]$b.Id) { return $false }
  if ($null -eq $a.Started -or $null -eq $b.Started) { throw "the start time of process $($a.Id) is unknown" }
  if ($null -ne $a.ParentId -and $null -ne $b.ParentId -and [int]$a.ParentId -ne [int]$b.ParentId) { return $false }
  return [Math]::Abs((([datetime]$a.Started) - ([datetime]$b.Started)).TotalMilliseconds) -le $tolerance.TotalMilliseconds
}

# A record of every process start and exit since it was opened: kind, PID,
# parent PID, image name and time (UTC). The installer's descendants are
# rebuilt from it, so a grandchild whose parent started and exited before the
# first look at the installer, or between two looks, is still found, and the
# exits tell which process held a PID when a child named it as its parent.
# -Read returns the records that arrived since its last call; -StartCanary
# starts a short-lived child of this shell, used as a barrier
# (Sync-ProcessTrace).
function New-ProcessTrace([scriptblock]$Read, [scriptblock]$StartCanary, [scriptblock]$Close, [int]$SettleMs = 0) {
  $trace = @{
    Read = $Read; StartCanary = $StartCanary; Close = $Close; SettleMs = $SettleMs
    # How far two observations of one process's start time may be apart.
    Tolerance = [TimeSpan]::FromSeconds(3)
    Records = [System.Collections.Generic.List[object]]::new()
    Opened = [datetime]::UtcNow
  }
  # Listed once the source is live, so every process missing here starts
  # later and has a start record.
  $trace.Existing = @(Get-ProcessParentMap)
  return $trace
}

# Takes every queued event of the given sources out of a PowerShell event
# queue ($ExecutionContext.Events.ReceivedEvents) in one step, under the
# queue's own lock, and returns them in arrival order; events of other sources
# stay queued. Events are taken by position, never by EventIdentifier:
# PowerShell numbers events without a lock (PSEventManager.GetNextEventId),
# so two events raised at once on different threads can share an identifier,
# and Remove-Event -EventIdentifier then removes both, the one not read yet
# included (and fails on the second removal: run 46421341090).
function Receive-QueuedEvents($queue, [string[]]$SourceIdentifiers) {
  $taken = [System.Collections.Generic.List[object]]::new()
  [System.Threading.Monitor]::Enter($queue.SyncRoot)
  try {
    $i = 0
    while ($i -lt $queue.Count) {
      $queued = $queue[$i]
      if ($SourceIdentifiers -ccontains $queued.SourceIdentifier) {
        $taken.Add($queued)
        $queue.RemoveAt($i)
      } else {
        $i++
      }
    }
  } finally {
    [System.Threading.Monitor]::Exit($queue.SyncRoot)
  }
  return $taken.ToArray()
}

# The trace on Windows: Win32_ProcessStartTrace and Win32_ProcessStopTrace,
# the kernel's process start and exit events, which also report processes
# that live for a moment. It needs an administrator; without one, or when a
# subscription fails, the run cannot prove what the installer started and
# stops.
function Start-ProcessTrace {
  if (-not $IsWindows) { throw 'process tracing needs Windows' }
  if (-not (IsAdmin)) { throw 'process tracing (Win32_ProcessStartTrace, Win32_ProcessStopTrace) needs an administrator' }
  $source = "g6-process-trace-$PID-$([guid]::NewGuid().ToString('N'))"
  $sources = @{ start = "$source-start"; stop = "$source-stop" }
  $cmd = Join-Path $env:SystemRoot 'System32\cmd.exe'
  try {
    $null = Register-CimIndicationEvent -ClassName Win32_ProcessStartTrace -SourceIdentifier $sources.start -ErrorAction Stop
    $null = Register-CimIndicationEvent -ClassName Win32_ProcessStopTrace -SourceIdentifier $sources.stop -ErrorAction Stop
    # Closures do not see this script's functions, so they hold the drain.
    $receive = ${function:Receive-QueuedEvents}
    $queue = $ExecutionContext.Events.ReceivedEvents
    $names = @($sources.start, $sources.stop)
    $read = {
      foreach ($queued in @(& $receive $queue $names)) {
        $trace = $queued.SourceEventArgs.NewEvent
        [pscustomobject]@{
          Kind = if ($queued.SourceIdentifier -eq $sources.start) { 'start' } else { 'stop' }
          Id = $trace.ProcessID; ParentId = $trace.ParentProcessID; Name = $trace.ProcessName
          Time = if ($null -ne $trace.TIME_CREATED) { [datetime]::FromFileTimeUtc([long]$trace.TIME_CREATED) } else { $null }
        }
      }
    }.GetNewClosure()
    $canary = {
      $psi = [System.Diagnostics.ProcessStartInfo]::new($cmd, '/d /c exit 0')
      $psi.UseShellExecute = $false
      $psi.CreateNoWindow = $true
      [System.Diagnostics.Process]::Start($psi)
    }.GetNewClosure()
    $close = {
      $errors = [System.Collections.Generic.List[string]]::new()
      foreach ($name in $sources.Values) {
        try { Unregister-Event -SourceIdentifier $name -ErrorAction Stop } catch { $errors.Add($_.Exception.Message) }
      }
      # After unregistering, so the drain takes what the subscriptions left queued.
      try { $null = & $receive $queue $names } catch { $errors.Add($_.Exception.Message) }
      if ($errors.Count -gt 0) { throw ($errors -join '; ') }
    }.GetNewClosure()
    # Real-time trace buffers are flushed about once a second, so records
    # logged on other processors can arrive after a later canary's record.
    return (New-ProcessTrace -Read $read -StartCanary $canary -Close $close -SettleMs 2000)
  } catch {
    foreach ($name in $sources.Values) { Unregister-Event -SourceIdentifier $name -ErrorAction SilentlyContinue }
    throw
  }
}

function Close-ProcessTrace($trace) {
  if (-not $trace) { return }
  & $trace.Close
}

# Adds the records that arrived since the last read. A record without a kind,
# PID, parent or time, or older than the trace, is not evidence.
function Read-ProcessTrace($trace) {
  foreach ($event in @(& $trace.Read)) {
    if ($null -eq $event -or @('start', 'stop') -cnotcontains $event.Kind -or $null -eq $event.Id -or
        $null -eq $event.ParentId -or $null -eq $event.Time -or [int]$event.Id -le 0 -or
        ([datetime]$event.Time).ToUniversalTime() -lt $trace.Opened.AddMinutes(-5)) {
      throw "malformed process trace record: $($event | ConvertTo-Json -Compress)"
    }
    $time = ([datetime]$event.Time).ToUniversalTime()
    $trace.Records.Add([pscustomobject]@{
      Index = $trace.Records.Count; Kind = [string]$event.Kind; Id = [int]$event.Id; ParentId = [int]$event.ParentId
      Name = [string]$event.Name; Time = $time; Started = if ($event.Kind -eq 'start') { $time } else { $null }
    })
  }
}

# A barrier: start a canary, then wait for the start and the exit record of
# that very process (its PID, start time and this shell as its parent), read
# after it started, and let the trace settle. Every process started or ended
# before the barrier then has its records read, or a record was lost. A
# canary that does not show up means the trace cannot be trusted, and this
# fails.
function Sync-ProcessTrace($trace, [int]$timeoutMs = 30000) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $from = $trace.Records.Count
  $canary = & $trace.StartCanary
  if (-not $canary) { throw 'could not start the process trace canary' }
  try {
    # Read at once: the held process keeps its PID and start time.
    $identity = [pscustomobject]@{ Id = $canary.Id; ParentId = $PID; Started = $canary.StartTime.ToUniversalTime() }
    if (-not $canary.WaitForExit($timeoutMs)) {
      $canary.Kill()
      $null = $canary.WaitForExit(5000)
    }
    while ($true) {
      Read-ProcessTrace $trace
      $starts = [System.Collections.Generic.List[object]]::new()
      for ($i = $from; $i -lt $trace.Records.Count; $i++) {
        $record = $trace.Records[$i]
        if ($record.Kind -eq 'start' -and (Test-SameProcess $record $identity $trace.Tolerance)) { $starts.Add($record) }
      }
      if ($starts.Count -gt 1) {
        throw "the process trace reported $($starts.Count) starts of canary process $($identity.Id); which one is the canary cannot be told"
      }
      if ($starts.Count -eq 1) {
        $stopped = $false
        for ($i = $from; $i -lt $trace.Records.Count -and -not $stopped; $i++) {
          $record = $trace.Records[$i]
          $stopped = $record.Kind -eq 'stop' -and $record.Id -eq $identity.Id -and $record.Time -ge $starts[0].Time
        }
        if ($stopped) { break }
      }
      if ($clock.ElapsedMilliseconds -ge $timeoutMs) {
        throw "the process trace did not report the start and exit of canary process $($identity.Id) within ${timeoutMs}ms; what the installer started cannot be proven"
      }
      Start-Sleep -Milliseconds 50
    }
  } finally {
    $canary.Dispose()
  }
  if ($trace.SettleMs -gt 0) { Start-Sleep -Milliseconds $trace.SettleMs }
  Read-ProcessTrace $trace
}

# Replays the trace in time order: every process known to have run since
# tracing began, oldest first, with the process that held its parent PID when
# it started (Parent) and the time it ended (Ended), when known. The processes
# listed when tracing began enter at their start times, and a start record of
# one of them is merged with it. A start record ends the earlier holder of its
# PID, whose exit record may still be on the way. A start under a parent PID
# that no process held at that time has no Parent; Get-ProcessLineage decides
# when that matters.
function Get-ProcessTimeline($trace) {
  $entries = [System.Collections.Generic.List[object]]::new()
  foreach ($listed in $trace.Existing) {
    $entries.Add([pscustomobject]@{
      Kind = 'start'; Id = [int]$listed.Id; ParentId = [int]$listed.ParentId; Name = '(running when tracing began)'
      Started = $listed.Started; Time = if ($null -eq $listed.Started) { [datetime]::MinValue } else { $listed.Started }
      Order = -1; Recorded = $false
    })
  }
  foreach ($record in $trace.Records) {
    $entries.Add([pscustomobject]@{
      Kind = $record.Kind; Id = $record.Id; ParentId = $record.ParentId; Name = $record.Name
      Started = $record.Started; Time = $record.Time; Order = $record.Index; Recorded = $true
    })
  }
  $holders = @{}
  $processes = [System.Collections.Generic.List[object]]::new()
  foreach ($entry in @($entries | Sort-Object Time, Order)) {
    $current = $holders[$entry.Id]
    if ($entry.Kind -eq 'stop') {
      if ($null -ne $current) {
        $current.Ended = $entry.Time
        $holders.Remove($entry.Id)
      }
      continue
    }
    if ($null -ne $current) {
      if ($null -ne $current.Started -and $null -ne $entry.Started -and (Test-SameProcess $current $entry $trace.Tolerance)) {
        if ($entry.Recorded -and -not $current.Recorded) {
          $current.Recorded = $true
          $current.Name = $entry.Name
        }
        continue
      }
      $current.Ended = $entry.Time
    }
    $process = [pscustomobject]@{
      Key = $processes.Count; Id = $entry.Id; ParentId = $entry.ParentId; Name = $entry.Name; Started = $entry.Started
      Ended = $null; Recorded = $entry.Recorded; Parent = $holders[$entry.ParentId]
    }
    $holders[$entry.Id] = $process
    $processes.Add($process)
  }
  return $processes.ToArray()
}

# The processes of a lineage: the root and every process started under it,
# oldest first. A process started after the root under a parent PID that no
# process held then as far as the trace shows means a record was lost: the
# lineage cannot be proven complete, so this fails.
function Get-ProcessLineage($timeline, $root) {
  $inLineage = @{}
  $members = [System.Collections.Generic.List[object]]::new()
  foreach ($process in $timeline) {
    if ($process.Key -ne $root.Key) {
      if ($null -eq $process.Started -or $process.Started -lt $root.Started) { continue }
      if ($null -eq $process.Parent) {
        throw "process $($process.Id) ($($process.Name)) started under process $($process.ParentId), which was not running then as far as the trace shows: a record was lost"
      }
      if (-not $inLineage.ContainsKey($process.Parent.Key)) { continue }
    }
    $inLineage[$process.Key] = $true
    $members.Add($process)
  }
  return $members.ToArray()
}

# Opens the listed process if it still runs and is the one listed (same PID
# and start time), holding a handle on Windows so its PID cannot be recycled
# while it is used; $null once it has exited.
function Open-ListedProcess($listed, [TimeSpan]$tolerance) {
  try {
    $proc = [System.Diagnostics.Process]::GetProcessById($listed.Id)
  } catch {
    if ($_.Exception.InnerException -is [System.ArgumentException]) { return $null }
    throw
  }
  try {
    if ($IsWindows) { $null = $proc.Handle }
    if ($proc.HasExited) {
      $proc.Dispose()
      return $null
    }
    $started = $proc.StartTime
    if ($null -eq $started) {
      # Off Windows an exited child waiting to be reaped has no start time;
      # on Windows the held handle always has one.
      if ($IsWindows) { throw "the start time of process $($listed.Id) cannot be read" }
      $proc.Dispose()
      return $null
    }
    $started = $started.ToUniversalTime()
  } catch {
    $proc.Dispose()
    if ($_.Exception.InnerException -is [System.InvalidOperationException]) { return $null }
    throw
  }
  if (-not (Test-SameProcess ([pscustomobject]@{ Id = $proc.Id; Started = $started }) $listed $tolerance)) {
    $proc.Dispose()
    return $null
  }
  return $proc
}

# Whether the listed process runs one of the allowed images. A process whose
# image cannot be read is not allowed.
function Test-ProcessPathAllowed($listed, [TimeSpan]$tolerance, [string[]]$AllowPaths) {
  $proc = Open-ListedProcess $listed $tolerance
  if (-not $proc) { return $false }
  try {
    $path = $proc.Path
  } catch {
    return $false
  } finally {
    $proc.Dispose()
  }
  if (-not $path) { return $false }
  $full = [IO.Path]::GetFullPath($path)
  foreach ($allow in $AllowPaths) {
    if ($full -ieq [IO.Path]::GetFullPath($allow)) { return $true }
  }
  return $false
}

# The lineage of a process: it and everything started under it, rebuilt from
# the trace on every look. The process must still be running (or held open)
# when this is called.
function New-ProcessLineage($trace, [System.Diagnostics.Process]$root) {
  if ($IsWindows) { $null = $root.Handle }
  return @{ Trace = $trace; Process = $root; Started = $root.StartTime.ToUniversalTime() }
}

# The running processes of a lineage. The listing is taken before a barrier,
# so every listed process that started since tracing began has its start
# record read by then: one that matches no process of the trace alive at the
# listing, or more than one, fails. Members running one of -AllowPaths, and
# everything started under them, are left out.
function Get-LineageSurvivors($lineage, [string[]]$AllowPaths = @()) {
  $trace = $lineage.Trace
  $tolerance = $trace.Tolerance
  $listedAt = [datetime]::UtcNow
  $listing = @(Get-ProcessParentMap)
  Sync-ProcessTrace $trace
  $timeline = @(Get-ProcessTimeline $trace)
  $byId = @{}
  foreach ($process in $timeline) {
    if (-not $byId.ContainsKey($process.Id)) { $byId[$process.Id] = [System.Collections.Generic.List[object]]::new() }
    $byId[$process.Id].Add($process)
  }
  $rootIdentity = [pscustomobject]@{ Id = $lineage.Process.Id; Started = $lineage.Started }
  $roots = @($byId[$rootIdentity.Id] | Where-Object { $_ -and $_.Recorded -and (Test-SameProcess $_ $rootIdentity $tolerance) })
  if ($roots.Count -ne 1) {
    throw "process $($rootIdentity.Id) has $($roots.Count) matching start records, so the processes it started cannot be tracked"
  }
  $members = @(Get-ProcessLineage $timeline $roots[0])
  $isMember = @{}
  foreach ($member in $members) { $isMember[$member.Key] = $true }
  $live = @{}
  foreach ($listed in $listing) {
    $alive = @($byId[[int]$listed.Id] | Where-Object { $_ -and ($null -eq $_.Ended -or $_.Ended -ge $listedAt) })
    if ($null -eq $listed.Started) {
      if (@($alive | Where-Object Recorded).Count -gt 0) { throw "the start time of process $($listed.Id) cannot be read" }
      continue
    }
    $matched = @($alive | Where-Object { $null -ne $_.Started -and (Test-SameProcess $_ $listed $tolerance) })
    if ($matched.Count -ne 1) {
      $what = if ($matched.Count -eq 0) { 'has no start record: a start record was lost' } else { "matches $($matched.Count) start records, so which one it is cannot be told" }
      throw "process $($listed.Id), started at $($listed.Started.ToString('o')) under process $($listed.ParentId), $what"
    }
    if ($isMember.ContainsKey($matched[0].Key)) { $live[$matched[0].Key] = $listed }
  }
  $allowed = @{}
  $survivors = [System.Collections.Generic.List[object]]::new()
  # Oldest first: a member's parent is decided before the member.
  foreach ($member in $members) {
    $listed = $live[$member.Key]
    $isAllowed = $null -ne $member.Parent -and $allowed.ContainsKey($member.Parent.Key)
    if (-not $isAllowed -and $null -ne $listed -and $AllowPaths.Count -gt 0) {
      $isAllowed = Test-ProcessPathAllowed $listed $tolerance $AllowPaths
    }
    if ($isAllowed) {
      $allowed[$member.Key] = $true
    } elseif ($null -ne $listed) {
      $survivors.Add([pscustomobject]@{ Id = $listed.Id; ParentId = $listed.ParentId; Started = $listed.Started; Name = $member.Name })
    }
  }
  return @{ Members = $members; Survivors = $survivors.ToArray() }
}

function Format-LineageProcesses($processes) {
  (@($processes) | ForEach-Object { "$($_.Id) ($($_.Name))" }) -join ', '
}

# Kills every process of the lineage, each only after it is opened as the
# very process listed. Returns the PIDs of the lineage's processes, the
# processes running at the first look and the processes it killed, once a
# listing checked by a barrier finds none of them running; whatever still
# runs at the deadline is named in the error, with any kill errors.
function Stop-InstallerLineage($lineage, [int]$timeoutMs = 15000) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  $killErrors = [System.Collections.Generic.List[string]]::new()
  $killed = [System.Collections.Generic.List[object]]::new()
  $running = $null
  while ($true) {
    $state = Get-LineageSurvivors $lineage
    if ($null -eq $running) { $running = @($state.Survivors) }
    if ($state.Survivors.Count -eq 0) {
      return @{
        Processes = @($state.Members | ForEach-Object { $_.Id } | Sort-Object -Unique)
        Running = $running; Killed = $killed.ToArray()
      }
    }
    if ($clock.ElapsedMilliseconds -ge $timeoutMs) {
      $detail = if ($killErrors.Count -gt 0) { " (kill errors: $($killErrors -join '; '))" } else { '' }
      throw "processes $(Format-LineageProcesses $state.Survivors) started under process $($lineage.Process.Id) are still running after they were killed$detail"
    }
    $opened = [System.Collections.Generic.List[System.Diagnostics.Process]]::new()
    try {
      foreach ($survivor in $state.Survivors) {
        $proc = Open-ListedProcess $survivor $lineage.Trace.Tolerance
        if (-not $proc) { continue }
        $opened.Add($proc)
        try {
          $proc.Kill($true)
          $killed.Add($survivor)
        } catch {
          $killErrors.Add("$($survivor.Id): $($_.Exception.Message)")
        }
      }
      foreach ($proc in $opened) {
        $null = $proc.WaitForExit([Math]::Max(0, $timeoutMs - [int]$clock.ElapsedMilliseconds))
      }
    } finally {
      foreach ($proc in $opened) { $proc.Dispose() }
    }
  }
}

# Kills a lineage on a failure path and describes the outcome for the failure
# message, so the original failure is still the one reported. The processes
# running before the kill are named: on a timeout they are what the installer
# waited on.
function Stop-InstallerLineageStatus($lineage) {
  try {
    $stopped = Stop-InstallerLineage $lineage
    if ($stopped.Running.Count -eq 0) { return 'installer processes killed: none was running' }
    return "installer processes killed: $(Format-LineageProcesses $stopped.Running)"
  } catch {
    return "installer process kill failed: $($_.Exception.Message)"
  }
}

# The kill-installer fault: the installer must still run when it is killed and
# end by that kill (.NET kills with exit code -1 on Windows, SIGKILL
# elsewhere). An installer that ended on its own first did not crash as the
# fault requires, so this fails. Returns the PIDs of the lineage's processes.
function Stop-InstallerAsCrash($lineage, [int]$timeoutMs) {
  $installer = $lineage.Process
  $stopped = Stop-InstallerLineage $lineage $timeoutMs
  $root = [pscustomobject]@{ Id = $installer.Id; Started = $lineage.Started }
  $rootKilled = @($stopped.Killed | Where-Object { Test-SameProcess $_ $root $lineage.Trace.Tolerance }).Count -gt 0
  $null = $installer.WaitForExit(5000)
  $exitCode = if ($installer.HasExited) { $installer.ExitCode } else { $null }
  $killCode = if ($IsWindows) { -1 } else { 137 }
  if (-not $rootKilled -or $exitCode -ne $killCode) {
    throw "the installer ended on its own (exit code $exitCode) before it was killed"
  }
  return $stopped.Processes
}

# Waits until no process of the lineage runs other than -AllowPaths and what
# those started; at the deadline the ones still running are named.
function Wait-LineageEnded($lineage, [int]$timeoutMs, [string[]]$AllowPaths = @()) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  while ($true) {
    $state = Get-LineageSurvivors $lineage $AllowPaths
    if ($state.Survivors.Count -eq 0) { return }
    if ($clock.ElapsedMilliseconds -ge $timeoutMs) {
      throw "processes $(Format-LineageProcesses $state.Survivors) started under process $($lineage.Process.Id) are still running"
    }
    Start-Sleep -Milliseconds 500
  }
}

# A process started under an installer that is still running fails the run;
# the whole lineage is killed first so nothing keeps changing the install.
function Assert-LineageEnded($lineage, [int]$timeoutMs, [string]$label, [string[]]$AllowPaths = @()) {
  try {
    Wait-LineageEnded $lineage $timeoutMs $AllowPaths
  } catch {
    $message = $_.Exception.Message
    $killed = Stop-InstallerLineageStatus $lineage
    Fail "${label}: $message ($killed)"
  }
}

# hooks.nsh asks to close an app that is still open and waits for a click.
# Nothing here answers it: a box shown by any process the app started (the
# installer of its own update) ends the run with its text (a product failure).
function Assert-NoStillOpenBox($lineage) {
  foreach ($survivor in @((Get-LineageSurvivors $lineage).Survivors)) {
    $box = @([MigrationDialogs]::Find([int]$survivor.Id, 'is still open'))
    if ($box.Count -gt 0) {
      $killed = Stop-InstallerLineageStatus $lineage
      Fail "the installer of the app's own update asks to close the app: $($box -join ' | ') ($killed)"
    }
  }
}

# Wait for the update installer with a deadline, polling so the caller can
# answer its dialogs from -OnTick. Every poll reads the new trace records;
# completeness comes from the records, not from the poll interval. On timeout
# every process started under the installer is killed, the kill is verified,
# and the run fails.
function Wait-InstallerExit($lineage, [int]$timeoutMs, [string]$label, [scriptblock]$OnTick) {
  $installer = $lineage.Process
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  while (-not $installer.HasExited) {
    if ($clock.ElapsedMilliseconds -ge $timeoutMs) {
      # what the installer shows while it waits: a box nobody answered names the hang
      $windows = if ('MigrationDialogs' -as [type]) { @([MigrationDialogs]::Describe($installer.Id)) } else { @() }
      $killed = Stop-InstallerLineageStatus $lineage
      $shown = if ($windows.Count -gt 0) { "; showing: $($windows -join ' | ')" } else { '' }
      Fail "$label did not end within ${timeoutMs}ms ($killed)$shown"
    }
    if ($OnTick) { & $OnTick }
    $null = $installer.WaitForExit(500)
    Read-ProcessTrace $lineage.Trace
  }
  Read-ProcessTrace $lineage.Trace
}

# Poll -Ready every $intervalMs while the installer runs, reading the new
# trace records before every look, the successful one included. Returns the
# first non-empty result of -Ready, or $null once the installer exits or the
# deadline passes; the caller tells those apart by the installer's state.
function Wait-InstallerState($lineage, [int]$timeoutMs, [int]$intervalMs, [scriptblock]$Ready) {
  $clock = [System.Diagnostics.Stopwatch]::StartNew()
  while (-not $lineage.Process.HasExited -and $clock.ElapsedMilliseconds -lt $timeoutMs) {
    Read-ProcessTrace $lineage.Trace
    $state = & $Ready
    if ($state) { return $state }
    $null = $lineage.Process.WaitForExit($intervalMs)
  }
  Read-ProcessTrace $lineage.Trace
  return $null
}

# Absent means the provider reports the path as not found. Any other lookup
# error is raised, so an unreadable leftover never counts as removed.
function Assert-PathAbsent([string]$path, [string]$label) {
  try {
    $null = Get-Item -LiteralPath $path -Force -ErrorAction Stop
  } catch [System.Management.Automation.ItemNotFoundException] {
    return
  }
  throw "$label still present at $path"
}

function Remove-PathVerified([string]$path, [string]$label) {
  if (-not $path) { return }
  if (Test-Path -LiteralPath $path) {
    Remove-Item -Recurse -Force -LiteralPath $path -ErrorAction Stop
  }
  Assert-PathAbsent $path $label
}

function Invoke-BoundedProcess([string]$filePath, [string[]]$arguments, [int]$timeoutMs, [string]$label) {
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $filePath
  $quoted = foreach ($arg in $arguments) {
    if ($arg.Length -eq 0 -or $arg -match '[\s"]') {
      '"' + ($arg -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"'
    } else {
      $arg
    }
  }
  $psi.Arguments = $quoted -join ' '
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $proc = [System.Diagnostics.Process]::new()
  $proc.StartInfo = $psi
  $tree = $null
  try {
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not $proc.Start()) { Fail "failed to start process to $label" }
    $tree = New-ProcessTree $proc
    $proc.StandardInput.Close()
    $outTask = $proc.StandardOutput.ReadToEndAsync()
    $errTask = $proc.StandardError.ReadToEndAsync()
    # One deadline covers the exit and the end of both output streams: a child
    # that inherited the pipes keeps them open after the process exits.
    $streams = [System.Threading.Tasks.Task]::WhenAll([System.Threading.Tasks.Task[]]@($outTask, $errTask))
    while (-not ($proc.HasExited -and $streams.IsCompleted)) {
      $remaining = $timeoutMs - [int]$clock.ElapsedMilliseconds
      if ($remaining -le 0) {
        $killed = Stop-ProcessTreeStatus $tree
        Fail "timed out after ${timeoutMs}ms while trying to $label ($killed)"
      }
      $slice = [Math]::Min(100, $remaining)
      if ($proc.HasExited) { $null = $streams.Wait($slice) } else { $null = $proc.WaitForExit($slice) }
      Update-ProcessTree $tree
    }
    $stderr = $errTask.GetAwaiter().GetResult()
    $null = $outTask.GetAwaiter().GetResult()
    if ($proc.ExitCode -ne 0) {
      $detail = if ($stderr) { ": $($stderr.Trim())" } else { '' }
      Fail "failed to $label (exit $($proc.ExitCode))$detail"
    }
  } finally {
    Close-ProcessTree $tree
    $proc.Dispose()
  }
}

function EnsureProxyTls {
  if ($script:proxyServerCert -and $script:proxyServerKey -and $script:proxyCaThumbprint) { return }
  if (-not (IsAdmin)) {
    Fail 'administrator privileges are required to import the ephemeral runner proxy CA silently into Cert:\LocalMachine\Root'
  }
  $opensslCmd = Get-Command openssl -ErrorAction SilentlyContinue
  $openssl = if ($opensslCmd) { $opensslCmd.Source } elseif (Test-Path 'C:\Program Files\Git\usr\bin\openssl.exe') { 'C:\Program Files\Git\usr\bin\openssl.exe' } else { $null }
  if (-not $openssl) { Fail 'openssl is required for isolated GitHub HTTPS proxy in unmodified mode' }
  $tlsDir = Join-Path $script:secretsDir 'proxy-tls'
  New-Item -ItemType Directory -Force -Path $tlsDir | Out-Null
  $caKey = Join-Path $tlsDir 'ca.key'
  $caPem = Join-Path $tlsDir 'ca.pem'
  $caCer = Join-Path $tlsDir 'ca.cer'
  $srvKey = Join-Path $tlsDir 'server.key'
  $srvCsr = Join-Path $tlsDir 'server.csr'
  $srvExt = Join-Path $tlsDir 'server.ext'
  $srvCert = Join-Path $tlsDir 'server.pem'
  Invoke-BoundedProcess $openssl @(
    'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1',
    '-subj', '/CN=SeuOffice Migration Runner CA',
    '-addext', 'basicConstraints=critical,CA:TRUE',
    '-addext', 'keyUsage=critical,keyCertSign,cRLSign',
    '-keyout', $caKey, '-out', $caPem
  ) 30000 'generate ephemeral runner proxy CA'
  $srvExtContent = @(
    'basicConstraints=CA:FALSE'
    'keyUsage=digitalSignature,keyEncipherment'
    'extendedKeyUsage=serverAuth'
    'subjectAltName=DNS:github.com,DNS:api.github.com'
  ) -join "`n"
  Set-Content -Encoding ascii -LiteralPath $srvExt -Value ($srvExtContent + "`n")
  Invoke-BoundedProcess $openssl @(
    'req', '-newkey', 'rsa:2048', '-nodes',
    '-subj', '/CN=github.com',
    '-keyout', $srvKey, '-out', $srvCsr
  ) 30000 'generate ephemeral runner proxy CSR'
  Invoke-BoundedProcess $openssl @(
    'x509', '-req', '-in', $srvCsr,
    '-CA', $caPem, '-CAkey', $caKey, '-CAcreateserial',
    '-days', '1', '-extfile', $srvExt, '-out', $srvCert
  ) 30000 'sign ephemeral runner proxy server certificate'
  Invoke-BoundedProcess $openssl @(
    'x509', '-in', $caPem, '-outform', 'DER', '-out', $caCer
  ) 30000 'convert ephemeral runner proxy CA to DER'
  # Import into LocalMachine\Root instead of CurrentUser\Root: CurrentUser\Root
  # raises a modal CryptUI confirmation dialog on interactive desktops and hangs CI.
  $imported = Import-Certificate -FilePath $caCer -CertStoreLocation 'Cert:\LocalMachine\Root'
  $script:proxyCaPem = $caPem
  $script:proxyCaThumbprint = $imported.Thumbprint
  $script:proxyServerCert = $srvCert
  $script:proxyServerKey = $srvKey
}

# The proxy TLS keys in $script:secretsDir are removed by the final cleanup
# on their own, so a failure there is not reported as a CA cleanup failure.
function CleanupProxyTls {
  if ($script:proxyCaThumbprint) {
    $certPath = "Cert:\LocalMachine\Root\$($script:proxyCaThumbprint)"
    if (Test-Path -LiteralPath $certPath) {
      Remove-Item -LiteralPath $certPath -Force -ErrorAction Stop
    }
    if (Test-Path -LiteralPath $certPath) {
      throw "ephemeral proxy CA still present in $certPath after removal"
    }
    $script:proxyCaThumbprint = $null
  }
}

function WaitForProxyReady([string]$errLogPath = $null) {
  for ($i = 0; $i -lt 50; $i++) {
    if ($script:feed -and $script:feed.HasExited) {
      $rawErr = if ($errLogPath -and (Test-Path -LiteralPath $errLogPath)) { Get-Content -Raw -LiteralPath $errLogPath } else { $null }
      $detail = if ($rawErr) { ": $($rawErr.Trim())" } else { '' }
      Fail "isolated GitHub HTTPS proxy exited early (exit $($script:feed.ExitCode))$detail"
    }
    try {
      $resp = Invoke-WebRequest -Uri "http://127.0.0.1:$FeedPort/__health" -TimeoutSec 2 -UseBasicParsing
      if ($resp.StatusCode -eq 200) { return }
    } catch { }
    Start-Sleep -Milliseconds 200
  }
  Fail "isolated GitHub HTTPS proxy did not become ready on 127.0.0.1:$FeedPort"
}

# One command line that the app's C runtime splits back into exactly
# `arguments` (CommandLineToArgvW rules): Start-Process joins a list with
# spaces and quotes nothing, so a path with a space became two arguments.
function WindowsArgv([string[]]$arguments) {
  @($arguments | ForEach-Object {
      if ($_ -ne '' -and $_ -notmatch '[\s"]') { return $_ }
      $quoted = [Text.StringBuilder]::new('"')
      $slashes = 0
      foreach ($ch in $_.ToCharArray()) {
        if ($ch -eq '\') { $slashes++; continue }
        # backslashes before a quote are doubled, and the quote escaped
        $run = if ($ch -eq '"') { 2 * $slashes + 1 } else { $slashes }
        $null = $quoted.Append([char]'\', $run).Append($ch)
        $slashes = 0
      }
      # backslashes before the closing quote are doubled
      $quoted.Append([char]'\', 2 * $slashes).Append('"').ToString()
    }) -join ' '
}
function StartApp([string[]]$extra, [switch]$NoCdp, [switch]$UseProxy) {
  $args = @()
  if (-not $NoCdp) { $args += "--remote-debugging-port=$Port" }
  if ($UseProxy -and -not $NoCdp) { $args += "--proxy-server=http://127.0.0.1:$FeedPort" }
  if ($extra) { $args += $extra }
  $saved = @{}
  $proxyKeys = @('HTTPS_PROXY', 'https_proxy', 'HTTP_PROXY', 'http_proxy', 'NO_PROXY', 'no_proxy', 'NODE_EXTRA_CA_CERTS')
  if ($UseProxy) {
    foreach ($k in $proxyKeys) { $saved[$k] = [Environment]::GetEnvironmentVariable($k, 'Process') }
    $proxyUrl = "http://127.0.0.1:$FeedPort"
    $env:HTTPS_PROXY = $proxyUrl
    $env:https_proxy = $proxyUrl
    $env:HTTP_PROXY = $proxyUrl
    $env:http_proxy = $proxyUrl
    $env:NO_PROXY = '127.0.0.1,localhost'
    $env:no_proxy = '127.0.0.1,localhost'
    if ($script:proxyCaPem) { $env:NODE_EXTRA_CA_CERTS = $script:proxyCaPem }
  }
  try {
    if ($args.Count -gt 0) {
      return (Start-Process -FilePath (Exe) -ArgumentList (WindowsArgv $args) -PassThru)
    }
    return (Start-Process -FilePath (Exe) -PassThru)
  } finally {
    if ($UseProxy) {
      foreach ($k in $proxyKeys) { [Environment]::SetEnvironmentVariable($k, $saved[$k], 'Process') }
    }
  }
}
function Hashes($name) {
  if (-not (Test-Path $ud)) { return }
  Get-ChildItem -Recurse -File $ud |
    Where-Object { $_.FullName -notmatch '\\(Crashpad|Cache|Code Cache|GPUCache|logs)\\' } |
    ForEach-Object { '{0} {1}' -f (Get-FileHash -Algorithm SHA256 $_.FullName).Hash, $_.FullName.Substring($ud.Length) } |
    Sort-Object | Set-Content (Join-Path $Out "userdata-$name.txt")
}
function Feed($installer, $version, $yml, $previousInstaller = $null, $previousVersion = $null) {
  $dir = Join-Path $script:workDir "feed-$version"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $make = @('make', '--file', $installer, '--version', $version, '--out', $dir)
  if ($yml) { $make += @('--yml', $yml) }
  & node (Join-Path $here 'feed.mjs') @make | Out-Null
  if ($LASTEXITCODE -ne 0) { Fail "feed for $version does not match the release files" }
  if ($previousInstaller -and (Test-Path "$previousInstaller.blockmap")) {
    Copy-Item -LiteralPath "$previousInstaller.blockmap" -Destination (Join-Path $dir "$(Split-Path -Leaf $previousInstaller).blockmap") -Force
  }
  if ($script:feed) { Stop-Process -Id $script:feed.Id -Force -ErrorAction SilentlyContinue; $script:feed = $null }
  $logPath = Join-Path $Out "feed-$version.log"
  $errLogPath = Join-Path $Out "feed-$version.err.log"
  if ($NoFeedRewrite) {
    EnsureProxyTls
    $proxyArgs = @(
      (Join-Path $here 'feed.mjs'), 'proxy',
      '--dir', $dir, '--port', "$FeedPort",
      '--version', $version, '--repo', 'seuput-inc/seuoffice',
      '--cert', $script:proxyServerCert, '--key', $script:proxyServerKey
    )
    if ($previousVersion) {
      $prevDir = Join-Path $script:workDir "feed-$previousVersion"
      $proxyArgs += @('--prev-version', $previousVersion, '--prev-dir', $prevDir)
    }
    $script:feed = Start-Process node -ArgumentList $proxyArgs -PassThru -NoNewWindow -RedirectStandardOutput $logPath -RedirectStandardError $errLogPath
    WaitForProxyReady $errLogPath
    Step 'proxy-ready' @{ port = $FeedPort; version = $version }
  } else {
    $script:feed = Start-Process node -ArgumentList (Join-Path $here 'feed.mjs'), 'serve', '--dir', $dir, '--port', $FeedPort `
      -PassThru -NoNewWindow -RedirectStandardOutput $logPath -RedirectStandardError $errLogPath
    $script:result.feedRewritten = $true
    & node (Join-Path $here 'feed.mjs') point --resources (Join-Path (InstallDir) 'resources') --url "http://127.0.0.1:$FeedPort/" |
      Out-Null
  }
}
function VerifyChannelYmlServed($version, $ymlPath, $slotName) {
  if (-not $ymlPath) { return }
  $logPath = Join-Path $Out "feed-$version.log"
  $verifyArgs = @((Join-Path $here 'feed.mjs'), 'verify-yml-log', '--log', $logPath, '--yml', $ymlPath)
  if ($NoFeedRewrite) {
    $verifyArgs += @('--expected-url-prefix', "https://github.com/seuput-inc/seuoffice/releases/download/v$version/")
  }
  $raw = & node @verifyArgs
  if ($LASTEXITCODE -ne 0) {
    Fail "original channel YML ($ymlPath) was not served and hash-verified over HTTP for v$version"
  }
  $script:result.channelYmlEvidence[$slotName] = ($raw | ConvertFrom-Json)
}
function ReadDpapiKeyHex([string]$profilePath) {
  $localState = Join-Path $profilePath 'Local State'
  if (-not (Test-Path -LiteralPath $localState -PathType Leaf)) { return $null }
  $parsed = [IO.File]::ReadAllText($localState) | ConvertFrom-Json
  if ($null -eq $parsed -or $null -eq $parsed.PSObject.Properties['os_crypt']) { return $null }
  $osCrypt = $parsed.os_crypt
  if ($null -eq $osCrypt -or $null -eq $osCrypt.PSObject.Properties['encrypted_key']) { return $null }
  $enc = [Convert]::FromBase64String([string]$osCrypt.encrypted_key)
  if ($enc.Length -le 5 -or [Text.Encoding]::ASCII.GetString($enc, 0, 5) -cne 'DPAPI') { return $null }
  Add-Type -AssemblyName System.Security
  $blob = New-Object byte[] ($enc.Length - 5)
  [Array]::Copy($enc, 5, $blob, 0, $blob.Length)
  $rawKey = [Security.Cryptography.ProtectedData]::Unprotect($blob, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser)
  return ([BitConverter]::ToString($rawKey) -replace '-', '').ToLowerInvariant()
}
# Local State with os_crypt.encrypted_key set to `encryptedKey`, every other
# field kept, those inside os_crypt too
function LocalStateWithKey($state, [string]$encryptedKey) {
  $osCrypt = $state.PSObject.Properties['os_crypt']
  if (-not $osCrypt) {
    $state | Add-Member -NotePropertyName os_crypt -NotePropertyValue ([pscustomobject]@{})
  } elseif ($osCrypt.Value -isnot [pscustomobject]) {
    Fail 'Local State has an os_crypt that is not a JSON object'
  }
  $state.os_crypt | Add-Member -NotePropertyName encrypted_key -NotePropertyValue $encryptedKey -Force
  return $state
}
# The key the shell seals the AI key with, made the way it makes it when the
# profile has none yet (crates/shell-ipc/a/src/secrets/platform.rs): 32 random
# bytes protected for the current user, "DPAPI" in front, base64 in Local State
# at os_crypt.encrypted_key, other keys kept. A Tauri origin makes it only when
# it first seals or opens a key, so a profile it ran in may have none.
function EnsureDpapiKeyHex([string]$profilePath) {
  $hex = ReadDpapiKeyHex $profilePath
  if ($hex) { return $hex }
  $localState = Join-Path $profilePath 'Local State'
  $state = [pscustomobject]@{}
  if (Test-Path -LiteralPath $localState -PathType Leaf) {
    $state = [IO.File]::ReadAllText($localState) | ConvertFrom-Json
    if ($state -isnot [pscustomobject]) { Fail "Local State is not a JSON object: $localState" }
  }
  Add-Type -AssemblyName System.Security
  $raw = New-Object byte[] 32
  [Security.Cryptography.RandomNumberGenerator]::Fill($raw)
  try {
    $blob = [Security.Cryptography.ProtectedData]::Protect($raw, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser)
  } finally {
    [Array]::Clear($raw, 0, $raw.Length)
  }
  $encrypted = [byte[]]([Text.Encoding]::ASCII.GetBytes('DPAPI') + $blob)
  $state = LocalStateWithKey $state ([Convert]::ToBase64String($encrypted))
  New-Item -ItemType Directory -Force -Path $profilePath | Out-Null
  $temporary = "$localState.tmp"
  [IO.File]::WriteAllText($temporary, ($state | ConvertTo-Json -Depth 20 -Compress), [Text.UTF8Encoding]::new($false))
  Move-Item -LiteralPath $temporary -Destination $localState -Force
  return (ReadDpapiKeyHex $profilePath)
}
# Whether the profile's recent list (recent.json, a JSON array of paths) has the
# document. Read strictly, as the app reads it: a damaged list is an empty one
# (ConvertFrom-Json takes an array that never closes).
function RecentHas([string]$leaf) {
  $recent = Join-Path $ud 'recent.json'
  if (-not (Test-Path -LiteralPath $recent -PathType Leaf)) { return $false }
  try { $json = [System.Text.Json.JsonDocument]::Parse([IO.File]::ReadAllText($recent)) } catch { return $false }
  try {
    if ($json.RootElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Array) { return $false }
    foreach ($item in $json.RootElement.EnumerateArray()) {
      if ($item.ValueKind -eq [System.Text.Json.JsonValueKind]::String -and (Split-Path -Leaf $item.GetString()) -ieq $leaf) { return $true }
    }
    return $false
  } finally {
    $json.Dispose()
  }
}
# Whether the shell's session record (session-record.json, written a moment
# after a tab changes) no longer lists a tab of the document: a stop before it
# drops the tab reopens the document at the next start. The record is written
# for an empty session too, so a missing or unreadable one does not count
# (g6-profile.mjs session-drops).
function SessionDropsDoc([string]$leaf) {
  & node (Join-Path $here 'g6-profile.mjs') session-drops --profile $ud --doc $leaf 2>$null | Out-Null
  return ($LASTEXITCODE -eq 0)
}
# Closes the document's tab as a person does and waits until the session
# record no longer lists it. A press may be lost while the document is still
# loading (G6 run 47156524773: the tab stayed), so it is pressed again every
# 3 s while the tab is there. Stopped before the record drops the tab, the
# origin reopens the document at its next start, and 0.13.0 restoring a
# document opens no update window (G6 run 47152034146; "no parent window 1"
# on macOS).
function UiCloseDocTabs($process, [string]$leaf) {
  $button = [System.Windows.Automation.ControlType]::Button
  $state = @{ polls = 0 }
  $null = UiWaitFor "the tab of $leaf closed and out of the session record" 60 -process $process -read {
    $close = UiControl $process @('Close tab', '탭 닫기') $button
    if ($close) {
      if ($state.polls % 6 -eq 0) { UiPress $close }
      $state.polls++
      return $null
    }
    SessionDropsDoc $leaf
  }
}
function UiWaitFor([string]$what, [int]$seconds, [scriptblock]$read, $process = $null) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  do {
    $value = & $read
    if ($value) { return $value }
    Start-Sleep -Milliseconds 500
  } while ($clock.Elapsed.TotalSeconds -lt $seconds)
  $seen = ''
  if ($null -ne $process) {
    $seen = "; seen: $(@(UiSeen $process) -join ' | ')"
  }
  Fail "Windows UI Automation timed out waiting for $what after ${seconds}s$seen"
}
# What UI Automation shows of the app when an expected control never came:
# every SeuOffice top-level window (any process, so a window of another
# instance shows up too) and the named controls under the app's own windows.
function UiSeen($process, [int]$limit = 120) {
  $seen = [System.Collections.Generic.List[string]]::new()
  try {
    $auto = [System.Windows.Automation.AutomationElement]
    $apps = @{}
    Get-Process -Name SeuOffice -ErrorAction SilentlyContinue | ForEach-Object { $apps[[int]$_.Id] = $true }
    foreach ($top in $auto::RootElement.FindAll('Children', [System.Windows.Automation.Condition]::TrueCondition)) {
      try { $state = $top.Current } catch { continue }
      if (-not $apps.ContainsKey([int]$state.ProcessId)) { continue }
      $seen.Add("window pid $($state.ProcessId)$(if ($state.ProcessId -eq $process.Id) { ' (started)' }) [$($state.ClassName)] '$($state.Name)' offscreen=$($state.IsOffscreen)")
      if ($state.ProcessId -ne $process.Id) { continue }
      foreach ($node in $top.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)) {
        if ($seen.Count -ge $limit) { break }
        try { $n = $node.Current } catch { continue }
        if ($n.Name) { $seen.Add("$($n.ControlType.ProgrammaticName -replace '^ControlType\.', '') '$($n.Name)'$(if ($n.IsOffscreen) { ' offscreen' })") }
      }
    }
    if ($seen.Count -eq 0) { $seen.Add("no SeuOffice window (started pid $($process.Id), exited=$($process.HasExited))") }
  } catch {
    $seen.Add("UI Automation read failed: $($_.Exception.Message)")
  }
  return $seen.ToArray()
}
# A control on screen; -Offscreen also finds one scrolled out of the window.
function UiControl($process, [string[]]$names, $type, $parent = $null, [switch]$Offscreen) {
  if ($process.HasExited) { Fail 'the installed app exited while reading its UI' }
  $roots = if ($null -ne $parent) { @($parent) } else {
    $owner = [System.Windows.Automation.PropertyCondition]::new(
      [System.Windows.Automation.AutomationElement]::ProcessIdProperty, [int]$process.Id)
    [System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $owner)
  }
  foreach ($root in $roots) {
    foreach ($name in $names) {
      $byName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $name)
      try { $nodes = $root.FindAll('Subtree', $byName) }
      catch [System.Windows.Automation.ElementNotAvailableException] { continue }
      foreach ($node in $nodes) {
        try {
          $state = $node.Current
          if (($Offscreen -or -not $state.IsOffscreen) -and $state.IsEnabled -and (-not $type -or $state.ControlType -eq $type)) { return $node }
        } catch [System.Windows.Automation.ElementNotAvailableException] { continue }
      }
    }
  }
}
# Presses a control as a click would. WebView2 (Chromium) gives a button that
# opens a popup (aria-haspopup, aria-expanded: Home's Settings entry)
# ExpandCollapse instead of Invoke; Expand runs its default action. An already
# expanded control is not pressed again, which would close what it opened.
function UiPress($control) {
  $pattern = $null
  if ($control.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
    return
  }
  if ($control.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$pattern)) {
    $state = $pattern.Current.ExpandCollapseState
    if ($state -ne [System.Windows.Automation.ExpandCollapseState]::Collapsed) {
      Fail "Windows UI Automation control is $state, not collapsed, so it was not pressed: $($control.Current.Name)"
    }
    $pattern.Expand()
    return
  }
  Fail "Windows UI Automation control supports neither Invoke nor ExpandCollapse: $($control.Current.Name)"
}
function UiScrollIntoView($control) {
  $pattern = $null
  if (-not $control.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$pattern)) {
    Fail "Windows UI Automation control does not support ScrollItem: $($control.Current.Name)"
  }
  $pattern.ScrollIntoView()
}
# A control on screen, or $null after scrolling one that is out of the
# window into view; the next poll reads it again on screen.
function UiOnScreen($process, [string[]]$names, $type) {
  $control = UiControl $process $names $type
  if ($control) { return $control }
  $hidden = UiControl $process $names $type -Offscreen
  if ($hidden) { UiScrollIntoView $hidden; Start-Sleep -Milliseconds 300 }
  return $null
}
function UiDialogAction($process, [string]$version, [string[]]$labels) {
  $button = [System.Windows.Automation.ControlType]::Button
  $dialog = UiControl $process @('Software Update', '소프트웨어 업데이트') ([System.Windows.Automation.ControlType]::Window)
  if ($dialog -and (UiControl $process @("v$version") $null $dialog)) {
    $errorAction = UiControl $process @('Retry', '다시 시도', 'Open Download Page', '다운로드 페이지 열기') $button $dialog
    if ($errorAction) { Fail "app offered $($errorAction.Current.Name) instead of completing the update" }
    return (UiControl $process $labels $button $dialog)
  }
}
# Dismisses what the app may show over Home when it starts, the first-run
# guide (Skip) or the recovery prompt (Decide later), and says whether it did.
# Both are modal to the page: nothing behind them is in the UI Automation tree
# until they close.
function UiDismissStartPrompt($process) {
  $button = [System.Windows.Automation.ControlType]::Button
  $skip = UiControl $process @('Skip', '건너뛰기') $button
  if ($skip) { UiPress $skip; Start-Sleep -Milliseconds 300; return $true }
  $recovery = UiControl $process @('Documents with unsaved content', '저장하지 않은 내용이 남아 있는 문서') $null
  if ($recovery) {
    $later = UiControl $process @('Decide later', '나중에 정하기') $button $recovery
    if ($later) { UiPress $later; Start-Sleep -Milliseconds 300; return $true }
  }
  return $false
}
# Where the Tauri shell keeps its pages' WebView2 store (store_for in
# crates/shell/src/native/policy.rs): Tauri's default when
# SEUOFFICE_USER_DATA is unset (NoFeedRewrite), else
# <userData>\webview2\<the first 16 bytes of the SHA-256 of that path, hex>.
# As g6-profile.mjs arguments.
function TauriStoreArgs {
  $root = $env:SEUOFFICE_USER_DATA
  if (-not $root) { return @() }
  $digest = [Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($root))
  $id = -join ($digest[0..15] | ForEach-Object { $_.ToString('x2') })
  return @('--tauri-storage-dir', [IO.Path]::Combine($root, 'webview2', $id))
}
# Whether the installed app is checked and updated through its UI: a Tauri
# build has no DevTools port, and the original feed is used with no port
# either. `Candidate` says the installed app is the candidate, not an origin
# a fault kept.
function InstalledThroughUi([switch]$Candidate) {
  ((OriginShell) -eq 'tauri') -or ($NoFeedRewrite -and $Candidate)
}
# Starts the installed app and checks what it kept, through its UI or through
# CDP (InstalledThroughUi). The app is left running.
function CheckInstalled([string]$expectedVersion, [switch]$Candidate) {
  if (InstalledThroughUi -Candidate:$Candidate) {
    $proc = StartApp @() -NoCdp
    UiCheckCandidate $proc $docLeaf $expectedVersion $g6Fixture
  } else {
    $null = StartApp @()
    Start-Sleep 10
    Probe @('check', '--seed', (Join-Path $Out 'seed.json'), '--version', $expectedVersion)
  }
}
# An Electron origin, seeded through CDP while it runs: probe.mjs seed, the
# localStorage marker (g6-profile.mjs seed-ls), then once it is stopped the
# G6 profile fixture. The fixture is made in both feed modes: the candidate
# is a Tauri build, checked through its UI and g6-profile.mjs verify, which
# reads it (CheckInstalled).
function SeedElectronOrigin {
  $null = StartApp @($doc)
  Start-Sleep 10
  Probe @('seed', '--out', $seedPath)
  & node (Join-Path $here 'g6-profile.mjs') seed-ls --port $Port --out $g6LsFile | Out-Null
  if ($LASTEXITCODE -ne 0) { Fail 'could not seed the Electron localStorage marker' }
  StopApp
  $dpapiHex = ReadDpapiKeyHex $ud
  if (-not $dpapiHex) { Fail 'Chromium Local State DPAPI key missing after Electron seed' }
  $dpapiHex | & node (Join-Path $here 'g6-profile.mjs') seed --profile $ud --project (Join-Path $Out 'g6-project') --doc $doc --ls-file $g6LsFile --out $g6Fixture --dpapi-key-stdin | Out-Null
  if ($LASTEXITCODE -ne 0) { Fail 'could not seed the G6 profile fixture for the Electron origin' }
  # Keep seed.json synchronized with the DPAPI-sealed OpenAI key written by g6-profile.mjs
  # so rollback verification via probe.mjs check compares against the exact same seeded key.
  $fixtureData = Get-Content -Raw -LiteralPath $g6Fixture | ConvertFrom-Json
  if (-not $fixtureData.aiKey -or -not $fixtureData.aiKey.plain) {
    Fail 'G6 profile fixture is missing sealed OpenAI key metadata'
  }
  $seedData = Get-Content -Raw -LiteralPath $seedPath | ConvertFrom-Json
  $seedData.aiKey = [string]$fixtureData.aiKey.plain
  $seedData | ConvertTo-Json -Depth 10 | Set-Content -Encoding utf8 -LiteralPath $seedPath
}
function UiCheckCandidate($process, [string]$docLeaf, [string]$expectedVersion, [string]$fixturePath) {
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $button = [System.Windows.Automation.ControlType]::Button
  $null = UiWaitFor "Recent document row ($docLeaf)" 90 -process $process -read {
    if (UiDismissStartPrompt $process) { return $null }
    # Home lists Recent below Quick start: on a small screen the row is there
    # but scrolled out of the window
    return (UiOnScreen $process @("Select $docLeaf", "$docLeaf 선택") ([System.Windows.Automation.ControlType]::CheckBox))
  }
  $settingsBtn = UiWaitFor 'Settings button' 30 -process $process -read { UiOnScreen $process @('Settings', '설정') $button }
  UiPress $settingsBtn
  $aboutBtn = UiWaitFor 'About tab' 30 -process $process -read { UiOnScreen $process @('About', '정보') $button }
  UiPress $aboutBtn
  $null = UiWaitFor "Settings > About version $expectedVersion" 30 -process $process -read {
    UiOnScreen $process @($expectedVersion, "$expectedVersion · Beta", "$expectedVersion · 베타") $null
  }
  $cancelBtn = UiControl $process @('Cancel', '취소') $button
  if ($cancelBtn) { UiPress $cancelBtn }
  $dpapiHex = ReadDpapiKeyHex $ud
  if (-not $dpapiHex) { Fail "Local State DPAPI key missing during candidate verification for v$expectedVersion" }
  $storeArgs = @(TauriStoreArgs)
  $dpapiHex | & node (Join-Path $here 'g6-profile.mjs') verify --profile $ud --fixture $fixturePath --dpapi-key-stdin --wait-storage-seconds 20 @storeArgs | Out-Null
  if ($LASTEXITCODE -ne 0) { Fail "candidate profile verification failed for v$expectedVersion" }
}
function UiTriggerUpdate($process, [string]$targetVersion) {
  Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
  $button = [System.Windows.Automation.ControlType]::Button
  # The update window comes up over Home only. A Tauri release reopens the
  # tabs it had a moment after it starts, and a document's tab in front of
  # Home hid the update the check had found (G6 run 47141940504). That tab is
  # closed as UiCloseDocTabs closes it: pressed, and pressed again every 3 s
  # while it stays (a press may be lost while the document loads, G6 run
  # 47156524773). True while a tab is still there.
  $tabs = @{ polls = 0 }
  $closingTab = {
    $close = UiControl $process @('Close tab', '탭 닫기') $button
    if (-not $close) { $tabs.polls = 0; return $false }
    if ($tabs.polls % 6 -eq 0) { UiPress $close }
    $tabs.polls++
    return $true
  }
  # The app's own first check, 15 s after start, may offer the update before
  # the menu is used; a start prompt hides the menu until it is dismissed.
  $first = UiWaitFor "update dialog offering v$targetVersion or app menu button" 60 -process $process -read {
    if (UiDismissStartPrompt $process) { return $null }
    if (UiDialogAction $process $targetVersion @('Update Now', '지금 업데이트')) { return @{ offered = $true } }
    if (& $closingTab) { return $null }
    $menu = UiControl $process @('Menu', '메뉴') $button
    if ($menu) { return @{ menu = $menu } }
  }
  $checkFromMenu = {
    param($menu)
    UiPress $menu
    $check = UiWaitFor 'Check for Updates menu item' 30 -process $process -read {
      UiControl $process @('Check for Updates…', '업데이트 확인…') ([System.Windows.Automation.ControlType]::MenuItem)
    }
    UiPress $check
  }
  if ($first.menu) { & $checkFromMenu $first.menu }
  # a tab that came in front after the check: closed, and the check asked for
  # again from Home's menu
  $state = @{ recheck = $false }
  $download = UiWaitFor "update dialog offering v$targetVersion" 120 -process $process -read {
    $offer = UiDialogAction $process $targetVersion @('Update Now', '지금 업데이트')
    if ($offer) { return $offer }
    if (& $closingTab) { $state.recheck = $true; return $null }
    if ($state.recheck) {
      $menu = UiControl $process @('Menu', '메뉴') $button
      if ($menu) { & $checkFromMenu $menu; $state.recheck = $false }
    }
  }
  UiPress $download
  $restart = UiWaitFor "Restart & Install control for v$targetVersion" 600 -process $process -read {
    UiDialogAction $process $targetVersion @('Restart & Install', '다시 시작 및 설치')
  }
  UiPress $restart
}
function IsAdmin {
  ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
}
# What the installer's windows say (crates/shell/bundle/hooks.nsh,
# SeuOfficeKeepInstalled): an update that keeps the installed version shows
# why on its progress page and waits for no one. Nothing is pressed: a run
# that needs an answer does not end, and fails.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class MigrationDialogs {
  delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, StringBuilder l, uint flags, uint ms, out IntPtr result);
  static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  // a top-level window's caption; GetWindowText reads no control of another process
  static string Text(IntPtr h) { var s = new StringBuilder(2048); GetWindowText(h, s, 2048); return s.ToString(); }
  // a control's text in another process: WM_GETTEXT, abort if hung, 2 s at most
  static string ControlText(IntPtr h) {
    var s = new StringBuilder(2048);
    IntPtr copied;
    if (SendMessageTimeout(h, 0x000D, (IntPtr)s.Capacity, s, 0x0002, 2000, out copied) == IntPtr.Zero) return "";
    return s.ToString();
  }
  // every visible top-level window of the process: class, caption and the
  // text of its static controls and buttons, for a run that waited in vain
  public static string[] Describe(int pid) {
    var shown = new List<string>();
    EnumWindows((h, l) => {
      uint owner;
      GetWindowThreadProcessId(h, out owner);
      if (owner != (uint)pid || !IsWindowVisible(h)) return true;
      var text = new StringBuilder();
      EnumChildWindows(h, (c, l2) => {
        var cls = Class(c);
        if (cls == "Static" || cls == "Button") {
          var t = ControlText(c).Trim();
          if (t.Length > 0) text.Append(cls == "Button" ? "[" + t + "] " : t + " ");
        }
        return true;
      }, IntPtr.Zero);
      shown.Add(Class(h) + " '" + Text(h) + "': " + text.ToString().Trim());
      return true;
    }, IntPtr.Zero);
    return shown.ToArray();
  }
  // the installer's boxes that say mustContain, left as they are
  public static string[] Find(int pid, string mustContain) {
    var found = new List<string>();
    EnumWindows((h, l) => {
      uint owner;
      GetWindowThreadProcessId(h, out owner);
      if (owner != (uint)pid || !IsWindowVisible(h) || Class(h) != "#32770") return true;
      var text = new StringBuilder();
      EnumChildWindows(h, (c, l2) => {
        if (Class(c) == "Static") text.Append(ControlText(c)).Append(' ');
        return true;
      }, IntPtr.Zero);
      if (text.ToString().Contains(mustContain)) {
        found.Add(Text(h) + ": " + text.ToString().Trim());
      }
      return true;
    }, IntPtr.Zero);
    return found.ToArray();
  }
}
'@
# The new exe's deny ACE while block-start holds it (Block-Start).
$script:startBlock = $null
$held = $null
$installerLineage = $null
$processTrace = $null
# Every lineage the run started; none may still be running when it passes.
$trackedLineages = [System.Collections.Generic.List[object]]::new()

# Denies running the exe (execute) to everyone, the way an application control
# policy or an antivirus keeps a program from starting; reading, renaming and
# deleting it stay allowed, so the installer can still take it away. An Image
# File Execution Options debugger does not stop the installer's launch of the
# new app (run 46551440580: it started under the installer with the debugger
# set in both registry views).
function Block-Start([string]$path) {
  $file = [IO.FileInfo]::new($path)
  $acl = [IO.FileSystemAclExtensions]::GetAccessControl($file, [Security.AccessControl.AccessControlSections]::Access)
  $rule = [Security.AccessControl.FileSystemAccessRule]::new(
    [Security.Principal.SecurityIdentifier]::new('S-1-1-0'), 'ExecuteFile', 'Deny')
  $acl.AddAccessRule($rule)
  [IO.FileSystemAclExtensions]::SetAccessControl($file, $acl)
  $script:startBlock = @{ Path = $path; Rule = $rule }
}
# Takes the deny ACE away again when the exe it was set on is still there.
function RestoreStartBlock {
  if (-not $script:startBlock) { return }
  $file = [IO.FileInfo]::new($script:startBlock.Path)
  if ($file.Exists) {
    $acl = [IO.FileSystemAclExtensions]::GetAccessControl($file, [Security.AccessControl.AccessControlSections]::Access)
    # after a rollback the path holds the previous exe, which never had it
    if ($acl.RemoveAccessRule($script:startBlock.Rule)) {
      [IO.FileSystemAclExtensions]::SetAccessControl($file, $acl)
    }
  }
  $script:startBlock = $null
}

# Enumerates the key's value names, so an empty value still counts as present,
# and any lookup or enumeration error is reported as not cleared.
function Test-RunOnceCleared([string]$keyPath, [string]$valueName) {
  try {
    $key = Get-Item -LiteralPath $keyPath -ErrorAction Stop
    $names = @($key.GetValueNames())
  } catch {
    return [ordered]@{ cleared = $false; error = "cannot enumerate ${keyPath}: $($_.Exception.Message)" }
  }
  if ($names -icontains $valueName) {
    return [ordered]@{ cleared = $false; error = $null }
  }
  return [ordered]@{ cleared = $true; error = $null }
}

function Resolve-RunOnceCommand([string]$command, [string]$expectedScript) {
  if ([string]::IsNullOrWhiteSpace($command)) {
    Fail 'RunOnce recovery command is empty'
  }
  if ($command -notmatch '^"([^"]+)"\s+/c\s+"([^"]+)"$') {
    Fail "unexpected RunOnce command format: $command"
  }
  $exeArg = $Matches[1]
  $scriptArg = $Matches[2]
  $expectedCmdExe = [IO.Path]::GetFullPath((Join-Path $env:SystemRoot 'System32\cmd.exe'))
  $expectedScriptFull = [IO.Path]::GetFullPath($expectedScript)
  $expectedCommand = "`"$expectedCmdExe`" /c `"$expectedScriptFull`""
  if ([IO.Path]::GetFullPath($exeArg) -ine $expectedCmdExe -or
      [IO.Path]::GetFullPath($scriptArg) -ine $expectedScriptFull -or
      $command -ine $expectedCommand) {
    Fail "unexpected RunOnce command: $command (expected $expectedCommand)"
  }
  return @{
    Executable = $exeArg
    Arguments = @('/c', "`"$scriptArg`"")
    Script = $scriptArg
  }
}

if ($NoFeedRewrite -and (-not $ToYml -or ($Next -and -not $NextYml))) {
  throw 'NoFeedRewrite requires original channel YML feeds (-ToYml and -NextYml)'
}

try {
  $parent = Get-Item -LiteralPath $roaming -Force -ErrorAction Stop
  if (-not $parent.PSIsContainer) { throw 'default application data parent is not a directory' }
  for ($dir = $parent; $dir; $dir = $dir.Parent) {
    if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "ambiguous reparse point $($dir.FullName)" }
  }
  if (@(Get-ChildItem -LiteralPath $roaming -Force -ErrorAction Stop | Where-Object { $_.Name -ieq 'seuoffice' }).Count -ne 0) {
    throw 'default SeuOffice profile already exists'
  }
  if ($NoFeedRewrite) {
    foreach ($webviewDir in $script:webviewStatePaths) {
      if (Test-Path -LiteralPath $webviewDir) {
        throw "pre-existing Tauri WebView2 state at $webviewDir"
      }
    }
  }
} catch {
  $result.blocked = "Cannot prove the default profile absent: $($_.Exception.Message)"
  Fail $result.blocked
}
Step 'profile' @{ location = 'ephemeral runner default profile'; path = $ud; initiallyAbsent = $true }
try {
  if ((Test-Path (Exe)) -and -not $Force) {
    Fail "SeuOffice is installed at $(InstallDir); rerun with -Force to use and change its data"
  }

  # 1. the Electron build to start from (both latest and stable channels supported)
  $dl = Join-Path $script:workDir 'from'
  New-Item -ItemType Directory -Force -Path $dl | Out-Null
  $dlPattern = if ($Channel -eq 'stable') { 'SeuOffice-Setup-*-stable.exe' } else { 'SeuOffice-Setup-*.exe' }
  gh release download $From --repo seuput-inc/seuoffice --dir $dl --pattern $dlPattern --clobber
  if ($Channel -eq 'stable') {
    $fromExe = Get-ChildItem $dl -Filter 'SeuOffice-Setup-*-stable.exe' | Select-Object -First 1
  } else {
    $fromExe = Get-ChildItem $dl -Filter 'SeuOffice-Setup-*.exe' |
      Where-Object { $_.Name -notmatch '-stable\.exe$' } | Select-Object -First 1
  }
  if (-not $fromExe) { Fail "no Windows installer for channel $Channel in release $From" }
  $p = Start-Process -FilePath $fromExe.FullName -ArgumentList '/S', '/currentuser' -PassThru
  $null = $p.Handle
  Wait-ProcessExitBounded $p 600000 'install of the origin Electron build'
  $fromVersion = ExeVersion
  $originShell = OriginShell
  Step 'installed' @{ installer = $fromExe.Name; channel = $Channel; exit = $p.ExitCode; dir = (InstallDir); version = $fromVersion; shell = $originShell }

  # 2. data the update must keep
  $doc = Join-Path $Out 'migration-test.docx'
  $docLeaf = Split-Path -Leaf $doc
  $seedPath = Join-Path $Out 'seed.json'
  $g6Fixture = Join-Path $Out 'g6-fixture.json'
  $g6LsFile = Join-Path $Out 'g6-localstorage.json'
  & node (Join-Path $here 'probe.mjs') make-docx $doc
  if ($originShell -eq 'tauri') {
    # A Tauri release has no DevTools port: the document is opened through
    # its UI (start prompts answered as a person would), and the data goes
    # into the profile while it is not running. The localStorage marker goes
    # into the import cache its shell page applies to its own WebView2 store
    # at the next start (g6-profile.mjs seed-native-ls).
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $originApp = StartApp @($doc) -NoCdp
    $null = UiWaitFor "$docLeaf in the recent list of v$fromVersion" 120 -process $originApp -read {
      if (UiDismissStartPrompt $originApp) { return $null }
      RecentHas $docLeaf
    }
    # The shell reopens at its next start the tabs it had (G6 run 47134060270:
    # the update start showed the document and no Home, so neither the Menu
    # nor, on the latest channel, the update window came). The document is
    # closed as a person closes it, so the update starts at Home, as an
    # Electron origin's does.
    UiCloseDocTabs $originApp $docLeaf
    StopApp
    & node (Join-Path $here 'g6-profile.mjs') seed-native-ls --profile $ud --out $g6LsFile | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'could not seed the localStorage marker into the Tauri import cache' }
    $dpapiHex = EnsureDpapiKeyHex $ud
    if (-not $dpapiHex) { Fail 'could not make the Local State DPAPI key for the Tauri origin' }
    $dpapiHex | & node (Join-Path $here 'g6-profile.mjs') seed --profile $ud --project (Join-Path $Out 'g6-project') --doc $doc --ls-file $g6LsFile --out $g6Fixture --dpapi-key-stdin | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail 'could not seed G6 profile fixture for the Tauri origin' }
    # what was seeded, without the key: the checks read it through the UI and g6-profile.mjs verify
    $fixtureData = Get-Content -Raw -LiteralPath $g6Fixture | ConvertFrom-Json
    [ordered]@{
      version = $fromVersion; shell = $originShell; recent = (RecentHas $docLeaf)
      localStorageKey = $fixtureData.localStorage.key; recovery = $fixtureData.recovery.title
    } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 -LiteralPath $seedPath
  } else {
    SeedElectronOrigin
  }
  Hashes 'seeded'
  Step 'seeded' (Get-Content -Raw $seedPath | ConvertFrom-Json)

  # 3. the update, through the app's dialog
  Feed $To $ToVersion $ToYml
  # Trace every process start and exit from before the app can start the
  # installer, so what the installer starts is known even when it exits at once.
  try {
    $processTrace = Start-ProcessTrace
  } catch {
    $result.blocked = "Cannot trace processes: $($_.Exception.Message)"
    Fail $result.blocked
  }
  $originApp = if ($originShell -eq 'tauri') { StartApp @() -NoCdp -UseProxy:$NoFeedRewrite } else { StartApp @() -UseProxy:$NoFeedRewrite }
  if ($originShell -eq 'tauri') {
    # This start applies the seeded marker to the origin's own store; the
    # import cache then gets a stand-in, so the marker lives only in that
    # store and a candidate that resets it fails the check
    $storeArgs = @(TauriStoreArgs)
    & node (Join-Path $here 'g6-profile.mjs') release-native-ls --profile $ud --ls-file $g6LsFile --platform win32 --wait-storage-seconds 60 @storeArgs | Out-Null
    if ($LASTEXITCODE -ne 0) { Fail "the $fromVersion app did not put the seeded localStorage marker into its own store" }
  }
  # The installer starts from here on. It may reuse the PID of a process
  # seen before, so its start time decides, not its PID.
  $installerSearchFrom = [datetime]::UtcNow
  $held = $null
  if ($Fault -eq 'lock-file') {
    # read share only: the file can be read, not renamed, moved or deleted,
    # and neither can the folder it sits in
    $target = Get-ChildItem (InstallDir) -Recurse -File |
      Where-Object { $_.Name -ne 'SeuOffice.exe' } | Select-Object -First 1
    $held = [IO.File]::Open($target.FullName, 'Open', 'Read', 'Read')
    Step 'file-held' @{ path = $target.FullName }
  }
  if ($originShell -eq 'tauri') {
    # the origin's own update dialog, walked as the candidate's is
    UiTriggerUpdate $originApp $ToVersion
  } else {
    & node (Join-Path $here 'probe.mjs') update --port $Port --version $ToVersion
    if ($LASTEXITCODE -ne 0) { Fail 'the update did not reach "downloaded"' }
  }
  VerifyChannelYmlServed $ToVersion $ToYml 'to'
  $t = [Diagnostics.Stopwatch]::StartNew()
  $installer = $null
  for ($i = 0; $i -lt 120 -and -not $installer; $i++) {
    $installer = Get-Process | Where-Object {
      $installerImage = ProcessImagePath $_
      $installerImage -and $installerImage -match '-updater\\pending\\' -and
        $(try { $_.StartTime.ToUniversalTime() -ge $installerSearchFrom } catch { $false })
    } | Select-Object -First 1
    if (-not $installer) { Start-Sleep -Milliseconds 500 }
  }
  if (-not $installer) { Fail 'the update did not start an installer' }
  # read the exit code later: the handle must be taken while the process runs
  $null = $installer.Handle
  # Everything the installer starts, rebuilt from the trace: a child
  # that exits before any look still links its own children.
  $installerLineage = New-ProcessLineage $processTrace $installer
  $trackedLineages.Add(@{ Lineage = $installerLineage; Label = 'the update installer' })
  Step 'installer-started' @{ path = $installer.Path; seconds = $t.Elapsed.TotalSeconds }
  $noticed = [System.Collections.Generic.List[string]]::new()
  if ($Fault -eq 'kill-installer' -and $installer) {
    # Wait until hooks.nsh registers RunOnce recovery and moves the previous
    # install aside, then kill the installer to simulate a mid-install crash.
    $runOnce = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
    $script = Join-Path $env:LOCALAPPDATA 'seuoffice-restore-previous.cmd'
    $killClock = [Diagnostics.Stopwatch]::StartNew()
    $command = Wait-InstallerState $installerLineage 60000 100 {
      $prop = Get-ItemProperty -LiteralPath $runOnce -Name SeuOfficeRestorePrevious -ErrorAction SilentlyContinue
      $hasCmd = ($null -ne $prop -and $null -ne $prop.PSObject.Properties['SeuOfficeRestorePrevious'] -and [string]$prop.SeuOfficeRestorePrevious)
      $hasPrevious = Test-Path -LiteralPath (Join-Path "$(InstallDir).previous" 'SeuOffice.exe') -PathType Leaf
      $hasScript = Test-Path -LiteralPath $script -PathType Leaf
      if ($hasCmd -and $hasPrevious -and $hasScript) { [string]$prop.SeuOfficeRestorePrevious }
    }
    if (-not $command) {
      if ($installer.HasExited) {
        Fail "kill-installer did not observe RunOnce registration and .previous backup before installer exited ($($installer.ExitCode))"
      }
      $killed = Stop-InstallerLineageStatus $installerLineage
      Fail "kill-installer did not observe RunOnce registration and .previous backup within 60s ($killed)"
    }
    # A crash takes the installer's processes down with it: none of them may
    # keep changing the install while the recovery runs. The kill is recorded
    # only once the installer itself ended by the kill and no process started
    # under it, rebuilt from the trace after a barrier, is still running.
    try {
      $killedProcesses = @(Stop-InstallerAsCrash $installerLineage 30000)
    } catch {
      Fail "kill-installer could not kill the installer's processes: $($_.Exception.Message)"
    }
    Step 'installer-killed' @{
      seconds = $killClock.Elapsed.TotalSeconds
      trackedProcesses = $killedProcesses
    }
    # Re-read RunOnce after the installer process has exited and validate the
    # exact registered executable, switch, and recovery script path before
    # executing the registered command as Windows sign-in RunOnce does.
    $postExitProp = Get-ItemProperty -LiteralPath $runOnce -Name SeuOfficeRestorePrevious -ErrorAction SilentlyContinue
    $command = if ($null -ne $postExitProp -and $null -ne $postExitProp.PSObject.Properties['SeuOfficeRestorePrevious']) {
      [string]$postExitProp.SeuOfficeRestorePrevious
    } else {
      $null
    }
    if (-not $command) {
      Fail 'kill-installer did not preserve RunOnce recovery after installer exit'
    }
    $parsedRunOnce = Resolve-RunOnceCommand $command $script
    $recovery = [ordered]@{
      registered = [bool]$command
      runOnceRegistered = [bool]$command
      runOnceCommandVerified = $true
      command = $command
      script = (Test-Path -LiteralPath $parsedRunOnce.Script -PathType Leaf)
      runOnceExitCode = $null
      runOnceCleared = $false
      previousAppRestored = $false
      uninstallKeyRestored = $false
    }
    Remove-ItemProperty -LiteralPath $runOnce -Name SeuOfficeRestorePrevious -ErrorAction Stop
    $restoreProc = Start-Process -FilePath $parsedRunOnce.Executable -ArgumentList $parsedRunOnce.Arguments -PassThru -NoNewWindow
    $null = $restoreProc.Handle
    Wait-ProcessExitBounded $restoreProc 300000 'the registered RunOnce recovery command'
    $recovery.exit = $restoreProc.ExitCode
    $recovery.runOnceExitCode = $restoreProc.ExitCode
    $runOnceCheck = Test-RunOnceCleared $runOnce 'SeuOfficeRestorePrevious'
    $recovery.runOnceCleared = ($runOnceCheck.cleared -eq $true)
    $recovery.runOnceQueryError = $runOnceCheck.error
    $recovery.scriptLeft = Test-Path -LiteralPath $parsedRunOnce.Script
    $recovery.previousLeft = Test-Path -LiteralPath "$(InstallDir).previous"
    $recovery.previousAppRestored = ((ExeVersion) -eq $fromVersion)
    $recovery.uninstallKeyRestored = (UninstallKeyMatches $fromVersion)
    Step 'sign-in-recovery' $recovery
    if ($recovery.runOnceExitCode -ne 0 -or $recovery.scriptLeft -or $recovery.previousLeft -or -not $recovery.runOnceCleared -or -not $recovery.previousAppRestored -or -not $recovery.uninstallKeyRestored) {
      Fail 'the sign-in recovery did not put the previous version and Uninstall key back'
    }
  } elseif ($Fault -eq 'block-start' -and $installer) {
    # The installer writes the new SeuOffice.exe first, then the rest of the
    # files, and starts it at the end. Once the new exe is staged beside
    # .previous and closed, running it is denied, so the installer's launch
    # fails and hooks.nsh must roll back and start the previous version again.
    # Either version may read x.y.z or x.y (ExeVersion drops a last ".0").
    $toShort = $ToVersion -replace '(\.0)+$', ''
    $blockedExe = Wait-InstallerState $installerLineage 180000 250 {
      $newExe = Exe
      if ((Test-Path -LiteralPath (Join-Path "$(InstallDir).previous" 'SeuOffice.exe') -PathType Leaf) -and
          (Test-Path -LiteralPath $newExe -PathType Leaf) -and
          (((ExeVersion) -replace '(\.0)+$', '') -eq $toShort)) {
        # still being written while another handle is open
        $closed = try { [IO.File]::Open($newExe, 'Open', 'Read', 'None').Dispose(); $true } catch { $false }
        if ($closed) {
          Block-Start $newExe
          $newExe
        }
      }
    }
    if (-not $blockedExe) {
      RestoreStartBlock
      $killed = Stop-InstallerLineageStatus $installerLineage
      Fail "block-start installer never staged v$ToVersion beside .previous ($killed)"
    }
    Step 'start-blocked' @{ path = $blockedExe; version = $ToVersion; seconds = $t.Elapsed.TotalSeconds }
    # Until the rollback has put the previous folder back, nothing may run
    # from the install folder: that would be the new version, started anyway.
    $script:newVersionRan = $false
    $watchNewVersion = {
      if ((Test-Path -LiteralPath "$(InstallDir).previous") -and (AppProcesses)) { $script:newVersionRan = $true }
    }
    Wait-InstallerExit $installerLineage 600000 'the block-start installer' $watchNewVersion
    Step 'installer-ended' @{ exit = $installer.ExitCode; noticed = $noticed; seconds = $t.Elapsed.TotalSeconds }
    # Only the app it started again, and what that app started, may outlive it.
    Assert-LineageEnded $installerLineage 30000 'the block-start installer left processes running' @((Exe))
    if ($script:newVersionRan) { Fail 'block-start did not block the new SeuOffice.exe launch' }
  } elseif ($installer) {
    # An update waits up to 90 s for the new app's start mark; 10 min is a
    # hang. One that keeps the installed version waits for no one: it says why
    # on its progress page and ends within a few tries and its notice.
    $installerLimit = 600000
    $noticeDialogs = if ($Fault -eq 'lock-file') {
      $installerLimit = 180000
      { foreach ($text in [MigrationDialogs]::Find($installer.Id, 'The installed version stays.')) { if (-not $noticed.Contains($text)) { $noticed.Add($text) } } }
    } else {
      # hooks.nsh asks to close an app that is still open and waits for a
      # click; nothing here answers it, so the run ends now with its text
      # instead of after the deadline (the box is a product failure)
      {
        $box = @([MigrationDialogs]::Find($installer.Id, 'is still open'))
        if ($box.Count -gt 0) {
          $killed = Stop-InstallerLineageStatus $installerLineage
          Fail "the installer asks to close the app that started it: $($box -join ' | ') ($killed)"
        }
      }
    }
    Wait-InstallerExit $installerLineage $installerLimit 'the installer' $noticeDialogs
    Step 'installer-ended' @{ exit = $installer.ExitCode; noticed = $noticed; seconds = $t.Elapsed.TotalSeconds }
    # Only the app it started, and what that app started, may outlive it.
    Assert-LineageEnded $installerLineage 30000 'the installer left processes running' @((Exe))
  }
  RestoreStartBlock
  for ($i = 0; $i -lt 90 -and -not (AppProcesses); $i++) { Start-Sleep 1 }
  Start-Sleep 5
  $started = [bool](AppProcesses)
  if ($held) { $held.Dispose(); $held = $null }
  StopApp
  # With the app stopped, nothing the installer started may still run.
  Assert-LineageEnded $installerLineage 30000 'processes started by the installer outlived the app'
  $version = ExeVersion
  $files = if (Test-Path (InstallDir)) { @(Get-ChildItem (InstallDir) | ForEach-Object Name) } else { @() }
  $uninstallRestored = (UninstallKeyMatches $fromVersion)
  Step 'after-install' @{
    version = $version; appStartedByInstaller = $started; autoRestarted = $started
    previousAppRestored = ($version -eq $fromVersion)
    uninstallKeyRestored = $uninstallRestored
    seconds = $t.Elapsed.TotalSeconds
    installDir = (InstallDir); installDirFiles = $files
  }

  if ($Fault -eq 'block-start') {
    if (-not $installer) { Fail 'no installer started' }
    if ($installer.ExitCode -ne 3) { Fail "block-start installer ended with $($installer.ExitCode), expected 3 (rolled back)" }
    if (-not $started) { Fail 'block-start rollback did not automatically restart the previous version' }
    if (-not $uninstallRestored) { Fail 'block-start rollback did not restore the previous Uninstall key' }
  }
  if ($Fault -eq 'lock-file') {
    # hooks.nsh: nothing written, exit code 5, the installed version started
    # again, all without an answer from anyone
    if (-not $installer) { Fail 'no installer started' }
    if ($installer.ExitCode -ne 5) { Fail "the installer ended with $($installer.ExitCode), expected 5 (kept the installed version)" }
    if ($noticed.Count -eq 0) { Fail 'the installer did not say it kept the installed version' }
    if (-not $started) { Fail 'the installed version was not started again' }
    if (-not $uninstallRestored) { Fail 'lock-file did not preserve the previous Uninstall key' }
  }

  # 4. the data, read by the app now installed
  $expected = if ($Fault -eq 'none') { $ToVersion } else { $fromVersion }
  if ($version -ne $expected) { Fail "installed version $version, expected $expected" }
  CheckInstalled $expected -Candidate:($Fault -eq 'none')
  StopApp
  Hashes 'checked'
  Step 'checked' @{ version = $expected }

  # 5. the new build updates itself from the same feed
  if ($Fault -eq 'none' -and $Next) {
    Feed $Next $NextVersion $NextYml $To $ToVersion
    $t = [Diagnostics.Stopwatch]::StartNew()
    $updaterUi = InstalledThroughUi -Candidate
    $updaterApp = if ($updaterUi) { StartApp @() -NoCdp -UseProxy:$NoFeedRewrite } else { StartApp @() }
    # The app starts the second installer: everything under the app is tracked.
    $secondLineage = New-ProcessLineage $processTrace $updaterApp
    $trackedLineages.Add(@{ Lineage = $secondLineage; Label = 'the second update' })
    if ($updaterUi) {
      UiTriggerUpdate $updaterApp $NextVersion
    } else {
      & node (Join-Path $here 'probe.mjs') update --port $Port --version $NextVersion
      if ($LASTEXITCODE -ne 0) { ProbeFailure 'the second update did not reach "downloaded"' ([bool]$ToReceipt) }
    }
    $downloadSeconds = $t.Elapsed.TotalSeconds
    VerifyChannelYmlServed $NextVersion $NextYml 'next'
    # what the updater took from the feed: actual completed HTTP GET 200/206 blockmap and range transfers only (HEAD and aborted excluded)
    $name = Split-Path -Leaf $Next
    $feedLogLines = @(Get-Content (Join-Path $Out "feed-$NextVersion.log"))
    $log = @($feedLogLines | Where-Object { $_ -match ('^GET\s+' + [regex]::Escape("/$name") + '\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$') })
    $ranges = @($log | Where-Object { $_ -match ' range ' })
    $blockMapRequests = @($feedLogLines | Where-Object { $_ -match ('^GET\s+' + [regex]::Escape("/$name.blockmap") + '\s+(range\s+\d+\s+\d+\s+bytes\s+\d+|bytes\s+\d+)$') })
    $download = @{
      seconds = $downloadSeconds; installerBytes = (Get-Item $Next).Length
      rangeRequests = $ranges.Count
      rangeBytes = ($ranges | ForEach-Object { [long]($_ -split ' ')[-1] } | Measure-Object -Sum).Sum
      wholeFile = [bool]($log | Where-Object { $_ -notmatch ' range ' })
      blockMapRequests = $blockMapRequests.Count
      blockMap = ($blockMapRequests.Count -gt 0)
    }
    Step 'second-update-download' $download
    for ($i = 0; $i -lt 180 -and (ExeVersion) -ne $NextVersion; $i++) {
      Assert-NoStillOpenBox $secondLineage
      Start-Sleep 1
    }
    # the installer starts the new app (--force-run): stop that one, not an earlier one
    for ($i = 0; $i -lt 90 -and -not (AppProcesses); $i++) { Start-Sleep 1 }
    Start-Sleep 10
    if ((ExeVersion) -ne $NextVersion) {
      # what the app left running and what it shows names a second update that never ran
      $left = @((Get-LineageSurvivors $secondLineage).Survivors)
      $windows = @($left | ForEach-Object { [MigrationDialogs]::Describe([int]$_.Id) })
      Fail "second update installed $(ExeVersion), expected $NextVersion (still running under the app: $(Format-LineageProcesses $left); showing: $($windows -join ' | '))"
    }
    StopApp
    CheckInstalled $NextVersion -Candidate
    StopApp
    Assert-LineageEnded $secondLineage 30000 'processes started by the second update outlived the app'
    Step 'second-update' @{ version = (ExeVersion) }
  }
  $toYmlVerified = [bool]($script:result.channelYmlEvidence.Contains('to') -and $script:result.channelYmlEvidence['to'].verified -eq $true)
  $nextYmlRequired = ($Fault -eq 'none' -and [bool]$Next)
  $nextYmlVerified = (-not $nextYmlRequired) -or [bool]($script:result.channelYmlEvidence.Contains('next') -and $script:result.channelYmlEvidence['next'].verified -eq $true)
  $script:result.originalChannelYmlUsed = $toYmlVerified -and $nextYmlVerified
  $result.unmodifiedCandidate = (-not $result.feedRewritten) -and (-not $result.resigned) -and $result.originalChannelYmlUsed
  # The pass is the last gate: no process started under an installer runs.
  foreach ($tracked in $trackedLineages) {
    Assert-LineageEnded $tracked.Lineage 30000 "$($tracked.Label) left processes running"
  }
  Step 'installer-processes-ended' @{ lineages = @($trackedLineages | ForEach-Object { $_.Label }) }
  $result.passed = $true
} catch {
  # An error thrown outside Fail is the run's failure too: recorded here, a
  # cleanup error below cannot take its place (run 46421341090).
  if (-not $script:result.Contains('failure') -or -not $script:result.failure) {
    $script:result.failure = $_.Exception.Message
  }
  throw
} finally {
  # The run's own failure leads any cleanup error raised below.
  $failurePrefix = if ($script:result.Contains('failure') -and $script:result.failure) { "$($script:result.failure); " } else { '' }
  $cleanupErrors = [System.Collections.Generic.List[string]]::new()
  try {
    RestoreStartBlock
  } catch {
    $cleanupErrors.Add("RestoreStartBlock: $($_.Exception.Message)")
  }
  try {
    if ($held) {
      $held.Dispose()
      $held = $null
    }
  } catch {
    $cleanupErrors.Add("ReleaseHeldFile: $($_.Exception.Message)")
  }
  try {
    Close-ProcessTrace $processTrace
    $processTrace = $null
  } catch {
    $cleanupErrors.Add("CloseProcessTrace: $($_.Exception.Message)")
  }
  try {
    if ($script:feed) {
      Stop-Process -Id $script:feed.Id -Force -ErrorAction SilentlyContinue
      $script:feed = $null
    }
  } catch {
    $cleanupErrors.Add("StopFeedProxy: $($_.Exception.Message)")
  }
  try {
    StopApp
  } catch {
    $cleanupErrors.Add("StopApp: $($_.Exception.Message)")
  }
  try {
    CleanupProxyTls
  } catch {
    $script:result.caCleanupFailed = $true
    $cleanupErrors.Add("CleanupProxyTls: $($_.Exception.Message)")
  }
  try {
    Remove-PathVerified $script:secretsDir 'proxy TLS secrets'
  } catch {
    $cleanupErrors.Add("RemoveSecretsDir: $($_.Exception.Message)")
  }
  try {
    Remove-PathVerified $script:workDir 'staged installers'
  } catch {
    $cleanupErrors.Add("RemoveWorkDir: $($_.Exception.Message)")
  }
  try {
    if ($NoFeedRewrite) {
      # every path is tried even when an earlier one fails
      foreach ($webviewDir in $script:webviewStatePaths) {
        try {
          Remove-PathVerified $webviewDir 'Tauri WebView2 state'
        } catch {
          $cleanupErrors.Add("RemoveWebViewState: $($_.Exception.Message)")
        }
      }
    }
  } catch {
    $cleanupErrors.Add("RemoveWebViewState: $($_.Exception.Message)")
  }
  if ($cleanupErrors.Count -gt 0) {
    $script:result.passed = $false
    $script:result.cleanupErrors = @($cleanupErrors)
    if (-not $script:result.Contains('failure') -or -not $script:result.failure) {
      $script:result.failure = ($cleanupErrors -join '; ')
    }
  }
  try {
    Save
  } catch {
    $cleanupErrors.Add("SaveResult: failed to save result.json: $($_.Exception.Message)")
  }
  if ($cleanupErrors.Count -gt 0) {
    throw "${failurePrefix}cleanup failed: $($cleanupErrors -join '; ')"
  }
}
