# Drives the Windows print dialog the app opens (WebView2 ShowPrintUI, the system dialog) the
# way a person would, from outside the app through UI Automation: it picks "Microsoft Print to
# PDF", presses Print, and answers "Save Print Output As" with -Out. The e2e job starts it next to
# a scenario that names `printTo`; e2e-check.mjs then reads the PDF. Every step goes to -Log, and
# on a failure the dialog's controls are listed there, so a run says what the dialog looked like.
param(
  [Parameter(Mandatory = $true)][string]$Out,
  [Parameter(Mandatory = $true)][string]$Log,
  [int]$TimeoutSec = 180
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Note([string]$text) { Add-Content -Path $Log -Value "$(Get-Date -Format o) $text" }

# runner-images #12328: some images ship without the printer, which only a FAIL here explains
$printer = Get-Printer -Name 'Microsoft Print to PDF' -ErrorAction SilentlyContinue
if (-not $printer) { Note 'FAIL: this runner has no "Microsoft Print to PDF" printer'; exit 3 }
$spooler = (Get-Service -Name Spooler).Status
Note "printer '$($printer.Name)' driver '$($printer.DriverName)' port '$($printer.PortName)'; spooler $spooler; image $env:ImageOS $env:ImageVersion"

$auto = [System.Windows.Automation.AutomationElement]
$scope = [System.Windows.Automation.TreeScope]
$any = [System.Windows.Automation.Condition]::TrueCondition
$deadline = (Get-Date).AddSeconds($TimeoutSec)

function Dump($element) {
  foreach ($child in $element.FindAll($scope::Descendants, $any)) {
    $c = $child.Current
    Note "  $($c.ControlType.ProgrammaticName) name='$($c.Name)' id='$($c.AutomationId)' class='$($c.ClassName)'"
  }
}

function Fail([string]$text, $element) {
  Note "FAIL: $text"
  if ($element) { Dump $element }
  exit 1
}

# A top-level window whose name matches, or a window inside one (an owned dialog of the app)
function Wait-Window([string]$pattern) {
  while ((Get-Date) -lt $deadline) {
    foreach ($top in $auto::RootElement.FindAll($scope::Children, $any)) {
      if ($top.Current.Name -match $pattern) { return $top }
      foreach ($inner in $top.FindAll($scope::Children, $any)) {
        if ($inner.Current.ControlType -eq [System.Windows.Automation.ControlType]::Window -and $inner.Current.Name -match $pattern) { return $inner }
      }
    }
    Start-Sleep -Milliseconds 250
  }
  return $null
}

function Find-In($element, [scriptblock]$match) {
  foreach ($child in $element.FindAll($scope::Descendants, $any)) {
    if (& $match $child.Current) { return $child }
  }
  return $null
}

$dialog = Wait-Window '^Print$'
if (-not $dialog) {
  Note 'FAIL: no Print dialog appeared; the top-level windows were:'
  foreach ($top in $auto::RootElement.FindAll($scope::Children, $any)) { Note "  '$($top.Current.Name)' class='$($top.Current.ClassName)'" }
  exit 1
}
Note "Print dialog: class '$($dialog.Current.ClassName)'"

$item = Find-In $dialog { param($c) $c.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $c.Name -eq 'Microsoft Print to PDF' }
if (-not $item) { Fail 'the Print dialog lists no "Microsoft Print to PDF"' $dialog }
$item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
Start-Sleep -Milliseconds 500
Note 'selected Microsoft Print to PDF'

$print = Find-In $dialog { param($c) $c.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $c.Name -match '^&?Print$' }
if (-not $print) { Fail 'the Print dialog has no Print button' $dialog }
$print.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
Note 'pressed Print'

$save = Wait-Window '^Save Print Output As$'
if (-not $save) { Fail 'no "Save Print Output As" dialog appeared' $null }
$name = Find-In $save { param($c) $c.ControlType -eq [System.Windows.Automation.ControlType]::Edit -and $c.AutomationId -eq '1001' }
if (-not $name) { Fail 'the save dialog has no file name field' $save }
$name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Out)
$button = Find-In $save { param($c) $c.ControlType -eq [System.Windows.Automation.ControlType]::Button -and $c.AutomationId -eq '1' }
if (-not $button) { Fail 'the save dialog has no Save button' $save }
$button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
Note "saved to $Out"

# the spooler writes the file after the dialog closes; done once its size holds still
$last = -1
while ((Get-Date) -lt $deadline) {
  if (Test-Path -LiteralPath $Out) {
    $size = (Get-Item -LiteralPath $Out).Length
    if ($size -gt 0 -and $size -eq $last) { Note "wrote $size bytes"; exit 0 }
    $last = $size
  }
  Start-Sleep -Milliseconds 500
}
Fail "the printer never finished $Out" $null
