# g6-run.mjs verifies provenance before calling this driver. Only the QA bridge
# is installed directly. Neither Tauri executable is launched by this script.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Blocked([string]$reason) { throw "BLOCKED G6 Windows: $reason" }

function LocalItem([string]$path) {
  if ($path -notmatch '^[A-Za-z]:\\' -or $path.Substring(2) -match '[:*?]' -or
      [IO.Path]::GetFullPath($path) -ine $path) { Blocked 'expected a canonical local path' }
  $item = Get-Item -Force -LiteralPath $path
  for ($p = $item; $null -ne $p;) {
    if ($p.Attributes -band [IO.FileAttributes]::ReparsePoint) { Blocked "redirected path: $path" }
    if ($p -is [IO.FileInfo]) { $p = $p.Directory } else { $p = $p.Parent }
  }
  return $item
}

function QaItem([string]$path, [bool]$directory = $false) {
  if (!$path.StartsWith("$qaRoot\", [StringComparison]::OrdinalIgnoreCase)) {
    Blocked 'all staged inputs and output must be inside RUNNER_TEMP\g6-qa'
  }
  $item = LocalItem $path
  if ($item.PSIsContainer -ne $directory) { Blocked "unexpected file type: $path" }
  return $item
}

function WaitFor([string]$what, [int]$seconds, [scriptblock]$read, [switch]$Control) {
  $clock = [Diagnostics.Stopwatch]::StartNew()
  do {
    $value = & $read
    if ($value) { return $value }
    Start-Sleep -Milliseconds 500
  } while ($clock.Elapsed.TotalSeconds -lt $seconds)
  if ($Control) { Blocked "no accessible $what after ${seconds}s" }
  throw "did not observe $what after ${seconds}s"
}

# Search only top-level windows of the exact installed process, including menus
# and secondary update windows. A renderer or another app's matching label is
# never enough on its own.
function Control($process, [string[]]$names, $type, $parent = $null) {
  if ($process.HasExited) { throw 'the installed app exited while reading its UI' }
  $roots = if ($null -ne $parent) { $parent } else {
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
          if (!$state.IsOffscreen -and $state.IsEnabled -and
              (!$type -or $state.ControlType -eq $type)) { return $node }
        } catch [System.Windows.Automation.ElementNotAvailableException] { continue }
      }
    }
  }
}

function Press($control) {
  $pattern = $null
  if (!$control.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    Blocked "control does not support Invoke: $($control.Current.Name)"
  }
  $pattern.Invoke()
}

function AppIdentity([string]$version) {
  $info = (LocalItem $exe).VersionInfo
  if ($info.ProductName -cne 'SeuOffice' -or $info.ProductVersion -cnotin @($version, "$version.0")) {
    throw "installed PE identity is $($info.ProductName) $($info.ProductVersion), expected SeuOffice $version"
  }
  if ((Get-AuthenticodeSignature -LiteralPath $exe).Status -ne 'NotSigned') {
    throw 'installed PE differs from the expected unsigned Windows QA signing mode'
  }
  $yml = LocalItem (Join-Path $install 'resources\app-update.yml')
  $actual = @([IO.File]::ReadAllLines($yml.FullName) | Where-Object { $_.Trim() } | Sort-Object)
  $expected = @("channel: $($plan.channel)", 'provider: generic', 'updaterCacheDirName: seuoffice-updater', 'url: http://127.0.0.1:8765/' | Sort-Object)
  if (Compare-Object $actual $expected -CaseSensitive) { throw 'installed app is not the fixed loopback QA channel' }
}

function RecentOnDisk {
  if (!(Test-Path -LiteralPath $recentFile -PathType Leaf)) { return $false }
  $json = [IO.File]::ReadAllText((LocalItem $recentFile).FullName)
  return ($json.TrimStart().StartsWith('[') -and ($json | ConvertFrom-Json) -icontains $document)
}

function RecentInApp($process) {
  $recovery = Control $process @('Documents with unsaved content', '저장하지 않은 내용이 남아 있는 문서') $null
  if ($recovery) {
    if (!(Control $process @('G6 Migration Recovery') $null $recovery)) {
      throw 'launch recovery list omitted the seeded G6 recovery copy'
    }
    $later = Control $process @('Decide later', '나중에 정하기') $button $recovery
    if ($later) { Press $later; Start-Sleep -Milliseconds 500 }
  }
  $row = Control $process @("Select $leaf", "$leaf 선택") ([System.Windows.Automation.ControlType]::CheckBox)
  for ($node = $row; $null -ne $node; $node = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($node)) {
    if ($node.Current.Name -cin @('Recent','최근 사용')) { return $row }
    if ($node.Current.ControlType -eq [System.Windows.Automation.ControlType]::Window) { break }
  }
}

function IsAdmin {
  ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
}

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class G6InstallerDialogs {
  delegate bool EnumProc(IntPtr hwnd, IntPtr lParam);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, StringBuilder l, uint flags, uint ms, out IntPtr result);
  static string Class(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  static string Text(IntPtr h) { var s = new StringBuilder(2048); GetWindowText(h, s, 2048); return s.ToString(); }
  static string ControlText(IntPtr h) {
    var s = new StringBuilder(2048);
    IntPtr copied;
    if (SendMessageTimeout(h, 0x000D, (IntPtr)s.Capacity, s, 0x0002, 2000, out copied) == IntPtr.Zero) return "";
    return s.ToString();
  }
  public static string[] Answer(int pid, string mustContain) {
    var answered = new List<string>();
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
        answered.Add(Text(h) + ": " + text.ToString().Trim());
        PostMessage(h, 0x0111, (IntPtr)1, IntPtr.Zero);
      }
      return true;
    }, IntPtr.Zero);
    return answered.ToArray();
  }
}
'@

function DialogAction($process, [string]$version, [string[]]$labels) {
  $dialog = Control $process @('Software Update', '소프트웨어 업데이트') ([System.Windows.Automation.ControlType]::Window)
  if ($dialog -and (Control $process @("v$version") $null $dialog)) {
    $errorAction = Control $process @('Retry','다시 시도','Open Download Page','다운로드 페이지 열기') $button $dialog
    if ($errorAction) { throw "app offered $($errorAction.Current.Name) instead of completing the update" }
    return (Control $process $labels $button $dialog)
  }
}

try {
  if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or
      $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
      $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:GITHUB_REPOSITORY -cne 'seuput-inc/seuoffice' -or
      $env:RUNNER_OS -cne 'Windows' -or $env:RUNNER_ARCH -cne 'X64' -or
      $env:GITHUB_RUN_ID -notmatch '^[1-9]\d*$' -or $env:GITHUB_RUN_ATTEMPT -notmatch '^[1-9]\d*$') {
    Blocked 'requires a disposable GitHub-hosted Windows x64 dispatch'
  }
  $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
  $homeDir = [Environment]::GetFolderPath('UserProfile')
  $roaming = [Environment]::GetFolderPath('ApplicationData')
  $local = [Environment]::GetFolderPath('LocalApplicationData')
  if ($identity.Name -ine "$env:COMPUTERNAME\runneradmin" -or $homeDir -ine 'C:\Users\runneradmin' -or
      $env:USERPROFILE -ine $homeDir -or $roaming -ine "$homeDir\AppData\Roaming" -or
      $env:APPDATA -ine $roaming -or $local -ine "$homeDir\AppData\Local" -or $env:LOCALAPPDATA -ine $local -or
      $env:SEUOFFICE_USER_DATA -or $env:ELECTRON_RUN_AS_NODE -or $env:NODE_OPTIONS) {
    Blocked 'default runner account, profile and launch environment required'
  }
  $null = LocalItem $roaming
  $null = LocalItem $local
  $qaRoot = (LocalItem (Join-Path $env:RUNNER_TEMP 'g6-qa')).FullName
  if ($qaRoot.StartsWith("$homeDir\", [StringComparison]::OrdinalIgnoreCase)) { Blocked 'QA output is inside user profile' }
  $plan = [IO.File]::ReadAllText((QaItem $env:G6_PLAN).FullName) | ConvertFrom-Json
  $out = (QaItem $env:G6_OUT $true).FullName
  $controlFile = (QaItem $env:G6_FEED_CONTROL).FullName
  if ($plan.channel -cnotin @('latest','stable') -or [IO.File]::ReadAllText($controlFile).Trim() -cne 'first') {
    Blocked 'expected one selected channel and a fresh first-stage feed'
  }
  $stable = if ($plan.channel -ceq 'stable') { '-stable' } else { '' }
  foreach ($stage in 'bridge','first','next') {
    $v = $plan.$stage.version
    if ($v -notmatch '^\d+\.\d+\.\d+$') { Blocked 'invalid version' }
    $suffix = if ($stage -eq 'bridge') { "$stable-migration-seam" } else { "-qa-loopback$stable" }
    if ((QaItem $plan.$stage.installer).Name -cne "SeuOffice-Setup-$v$suffix.exe") {
      Blocked "not the expected $stage QA-only installer"
    }
  }
  if ([version]$plan.bridge.version -ge [version]$plan.first.version -or
      [version]$plan.first.version -ge [version]$plan.next.version) { Blocked 'versions do not strictly increase' }
  $profileDir = Join-Path $roaming 'seuoffice'
  $recentFile = Join-Path $profileDir 'recent.json'
  $cache = Join-Path $local 'seuoffice-updater'
  $install = Join-Path $local 'Programs\SeuOffice'
  $exe = Join-Path $install 'SeuOffice.exe'
  foreach ($dir in @($profileDir,$cache,$install,(Join-Path $local 'SeuOffice'),(Join-Path $env:ProgramFiles 'SeuOffice'))) {
    if (Test-Path -LiteralPath $dir) { Blocked "pre-existing app state at $dir" }
  }
  foreach ($hive in 'HKCU:\Software','HKLM:\Software','HKLM:\Software\WOW6432Node') {
    $key = "$hive\Microsoft\Windows\CurrentVersion\Uninstall"
    if (Test-Path -LiteralPath $key) {
      foreach ($entry in (Get-ChildItem -LiteralPath $key)) {
        if ($entry.PSChildName -ieq 'SeuOffice' -or $entry.GetValue('DisplayName','') -like 'SeuOffice*') {
          Blocked 'existing registered installation'
        }
      }
    }
  }
  if (Get-Process -Name SeuOffice -ErrorAction SilentlyContinue) { Blocked 'app already running' }

  $fault = if ($env:G6_FAULT) { $env:G6_FAULT } else { 'none' }
  if ($fault -cnotin @('none', 'kill-installer', 'block-start', 'lock-file')) {
    Blocked "unknown fault $fault"
  }
  if ($fault -eq 'block-start' -and -not (IsAdmin)) {
    Blocked 'block-start requires an administrator (Image File Execution Options)'
  }
  $ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\SeuOffice.exe'
  $held = $null
  $profileFixture = Join-Path $out 'g6-fixture.json'
  $projectDir = Join-Path $out 'g6-project'

  $leaf = 'g6-' + [guid]::NewGuid().ToString('N') + '.docx'
  $document = Join-Path $out $leaf
  & node (Join-Path $PSScriptRoot 'probe.mjs') make-docx $document
  if ($LASTEXITCODE -ne 0) { throw 'could not create synthetic document' }
  $digest = (Get-FileHash -LiteralPath $document -Algorithm SHA256).Hash.ToLowerInvariant()
  $setup = Start-Process -FilePath $plan.bridge.installer -ArgumentList '/S','/currentuser' -PassThru
  if (!$setup.WaitForExit(600000) -or $setup.ExitCode -ne 0) { throw 'direct bridge install failed' }
  AppIdentity $plan.bridge.version
  if (Get-Process -Name SeuOffice -ErrorAction SilentlyContinue) { Blocked 'unexpected auto-start by bridge setup' }
  $app = Start-Process -FilePath $exe -ArgumentList "`"$document`"" -PassThru
  $null = WaitFor 'the bridge to record the exact open path in its default profile' 120 { RecentOnDisk }
  try {
    Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
    $button = [System.Windows.Automation.ControlType]::Button
  } catch { Blocked "Windows UI Automation unavailable: $($_.Exception.Message)" }
  $close = WaitFor 'bridge document tab Close button' 90 { Control $app @('Close tab','탭 닫기') $button } -Control
  Press $close
  $homeControl = WaitFor 'bridge onboarding Skip or Recent document row' 90 {
    $skip = Control $app @('Skip','건너뛰기') $button
    if ($skip) { return $skip }
    RecentInApp $app
  } -Control
  if ($homeControl.Current.ControlType -eq $button) {
    Press $homeControl
    $null = WaitFor 'bridge Recent document row' 90 { RecentInApp $app } -Control
  }
  & node (Join-Path $PSScriptRoot 'g6-profile.mjs') seed --profile $profileDir --project $projectDir --doc $document --out $profileFixture
  if ($LASTEXITCODE -ne 0) { throw 'could not seed G6 §1 profile data (settings, AI key, project chat, recovery)' }

  foreach ($stage in 'first','next') {
    $target = $plan.$stage
    if ($stage -eq 'next') {
      $staged = "$controlFile.next"
      if (Test-Path -LiteralPath $staged) { Blocked 'stage switch already present' }
      [IO.File]::WriteAllText($staged, 'next')
      [IO.File]::Move($staged, $controlFile, $true)
      if (!(DialogAction $app $target.version @('Update Now','지금 업데이트'))) {
        $menu = WaitFor 'app menu button' 60 { Control $app @('Menu','메뉴') $button } -Control
        Press $menu
        $check = WaitFor 'Check for Updates menu item' 30 {
          Control $app @('Check for Updates…','업데이트 확인…') ([System.Windows.Automation.ControlType]::MenuItem)
        } -Control
        Press $check
      }
    }
    if ($stage -eq 'first' -and $fault -eq 'lock-file') {
      $lockTarget = Get-ChildItem -LiteralPath $install -Recurse -File |
        Where-Object { $_.Name -ne 'SeuOffice.exe' } | Select-Object -First 1
      if (-not $lockTarget) { throw 'no non-exe file found to lock inside install directory' }
      $held = [IO.File]::Open($lockTarget.FullName, 'Open', 'Read', 'Read')
    }
    $download = WaitFor "$stage update dialog offering v$($target.version)" 120 {
      DialogAction $app $target.version @('Update Now','지금 업데이트')
    } -Control
    Press $download
    $restart = WaitFor "$stage Restart & Install control" 600 {
      DialogAction $app $target.version @('Restart & Install','다시 시작 및 설치')
    } -Control
    $pending = @(Get-ChildItem -LiteralPath (Join-Path $cache 'pending') -File -Filter '*.exe')
    if ($pending.Count -ne 1 -or
        (Get-FileHash -LiteralPath (LocalItem $pending[0].FullName).FullName).Hash -cne (Get-FileHash -LiteralPath $target.installer).Hash) {
      throw "$stage downloaded installer bytes differ from the verified QA artifact"
    }
    $before = [datetime]::UtcNow
    Press $restart
    $installer = WaitFor "$stage updater to launch the verified pending installer" 120 {
      foreach ($candidate in (Get-Process -Name $pending[0].BaseName -ErrorAction SilentlyContinue)) {
        if ($candidate.Path -ieq $pending[0].FullName -and $candidate.StartTime.ToUniversalTime() -ge $before) {
          $null = $candidate.Handle
          return $candidate
        }
      }
    }
    if ($stage -eq 'first' -and $fault -ne 'none') {
      if ($fault -eq 'block-start') {
        New-Item -Force -Path $ifeo | Out-Null
        Set-ItemProperty -Path $ifeo -Name Debugger -Value 'C:\migration-test\no-such-debugger.exe'
      }
      if ($fault -eq 'kill-installer') {
        Start-Sleep 5
        Stop-Process -Id $installer.Id -Force
        $runOnce = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
        $cmd = (Get-ItemProperty $runOnce -ErrorAction SilentlyContinue).SeuOfficeRestorePrevious
        $restoreScript = Join-Path $local 'seuoffice-restore-previous.cmd'
        if ($cmd) {
          Remove-ItemProperty $runOnce -Name SeuOfficeRestorePrevious
          & cmd.exe /c $restoreScript
          if ((Test-Path -LiteralPath $restoreScript) -or (Test-Path -LiteralPath "$install.previous")) {
            throw 'sign-in recovery left restore script or .previous folder behind'
          }
        }
      } elseif ($fault -eq 'lock-file') {
        $answered = @()
        for ($i = 0; $i -lt 1200 -and -not $installer.HasExited; $i++) {
          $answered += [G6InstallerDialogs]::Answer($installer.Id, 'stays as it is')
          Start-Sleep -Milliseconds 500
        }
        if (!$installer.HasExited) { Stop-Process -Id $installer.Id -Force; throw 'locked-file installer hung' }
        if ($installer.ExitCode -ne 5) { throw "locked-file installer exited $($installer.ExitCode), expected 5" }
        if ($answered.Count -eq 0) { throw 'locked-file installer did not show the keep-installed message box' }
      } else {
        if (!$installer.WaitForExit(600000)) { Stop-Process -Id $installer.Id -Force; throw 'block-start installer hung' }
      }
      if ($fault -eq 'block-start' -and (Test-Path $ifeo)) { Remove-Item -Force -Path $ifeo }
      if ($held) { $held.Dispose(); $held = $null }
      AppIdentity $plan.bridge.version
      $restored = Get-Process -Name SeuOffice -ErrorAction SilentlyContinue | Select-Object -First 1
      if (-not $restored) { $restored = Start-Process -FilePath $exe -PassThru }
      $null = WaitFor 'rolled-back bridge Recent document row' 90 { RecentInApp $restored } -Control
      & node (Join-Path $PSScriptRoot 'g6-profile.mjs') verify --profile $profileDir --fixture $profileFixture --skip-localstorage-import
      if ($LASTEXITCODE -ne 0) { throw "rollback under $fault lost seeded §1 profile data" }
      if (!(RecentOnDisk) -or (Get-FileHash -LiteralPath $document).Hash -ine $digest) {
        throw "rollback under $fault did not preserve document or recent list"
      }
      $rollback = [ordered]@{stage='first'; fault=$fault; rolledBackTo=$plan.bridge.version; profile=$profileDir; document=$digest; recent=$true; settings=$true; aiKey=$true; projectChat=$true; recovery=$true}
      Write-Output ('G6_FAULT_EVENT ' + ($rollback | ConvertTo-Json -Compress))
      break
    }
    if (!$app.WaitForExit(120000)) { throw "$stage update did not exit the old process" }
    if (!$installer.WaitForExit(600000) -or $installer.ExitCode -ne 0) { throw "$stage updater installer failed" }
    $app = WaitFor "$stage installer to start the new --updated app" 600 {
      foreach ($proc in (Get-CimInstance Win32_Process -Filter "Name = 'SeuOffice.exe'")) {
        if ($proc.ExecutablePath -ine $exe -or $proc.CreationDate.ToUniversalTime() -lt $before -or
            $proc.CommandLine -notmatch '(?:^|\s)"?--updated"?(?:\s|$)' -or $proc.CommandLine -match '(?:^|\s)--type=') { continue }
        $owner = Invoke-CimMethod -InputObject $proc -MethodName GetOwnerSid
        if ($owner.ReturnValue -ne 0 -or $owner.Sid -ne $identity.User.Value) { throw 'relaunched under another account' }
        return (Get-Process -Id $proc.ProcessId -ErrorAction SilentlyContinue)
      }
    }
    $null = WaitFor "$stage installer commit and app start mark" 150 {
      $mark = Join-Path $profileDir 'shell-started.txt'
      (Test-Path -LiteralPath (Join-Path $install '.seuoffice-install-complete') -PathType Leaf) -and
        (Test-Path -LiteralPath $mark -PathType Leaf) -and [IO.File]::ReadAllText((LocalItem $mark).FullName).Trim() -ceq $target.version
    }
    AppIdentity $target.version
    $null = WaitFor "$stage Recent document row in relaunched app" 90 { RecentInApp $app } -Control
    & node (Join-Path $PSScriptRoot 'g6-profile.mjs') verify --profile $profileDir --fixture $profileFixture
    if ($LASTEXITCODE -ne 0) {
      throw "$stage did not preserve seeded settings, AI key, project chat, recovery copy or localStorage import"
    }
    if ($app.HasExited -or !(RecentOnDisk) -or (Get-FileHash -LiteralPath $document).Hash -ine $digest) {
      throw "$stage did not preserve the document and default profile"
    }
    $arrival = [ordered]@{stage=$stage; version=$target.version; profile=$profileDir; document=$digest; recent=$true; localStorageImport=$true; settings=$true; aiKey=$true; projectChat=$true; recovery=$true}
    Write-Output ('G6_EVENT ' + ($arrival | ConvertTo-Json -Compress))
  }
} catch {
  if ($ifeo -and (Test-Path $ifeo)) { Remove-Item -Force -Path $ifeo -ErrorAction SilentlyContinue }
  if ($held) { $held.Dispose(); $held = $null }
  $message = $_.Exception.Message
  if ($message.StartsWith('BLOCKED G6')) {
    Write-Output ('G6_BLOCKED ' + ($message -replace '^BLOCKED G6 Windows: ', ''))
    [Console]::Error.WriteLine($message)
    exit 3
  }
  [Console]::Error.WriteLine("FAILED G6 Windows: $message")
  exit 1
}
