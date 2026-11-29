# Drives the Windows print dialog the app opens (WebView2 ShowPrintUI, the system dialog) the
# way a person would, from outside the app through UI Automation (with a Win32 HWND fallback when
# UIA proxies on the runner expose Win32 dialog controls only as ControlType.Pane): it picks
# "Microsoft Print to PDF", presses Print, and answers "Save Print Output As" with -Out. The e2e
# job starts it next to a scenario that names `printTo`; e2e-check.mjs then reads the PDF. Every
# step goes to -Log, and on a failure the dialog's controls are listed there, so a run says what
# the dialog looked like.
param(
  [Parameter(Mandatory = $true)][string]$Out,
  [Parameter(Mandatory = $true)][string]$Log,
  [int]$TimeoutSec = 180
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

$Out = [System.IO.Path]::GetFullPath($Out)

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class Win32DialogDriver {
  private const uint PROCESS_VM_OPERATION = 0x0008;
  private const uint PROCESS_VM_READ = 0x0010;
  private const uint PROCESS_VM_WRITE = 0x0020;
  private const uint MEM_COMMIT = 0x1000;
  private const uint MEM_RESERVE = 0x2000;
  private const uint MEM_RELEASE = 0x8000;
  private const uint PAGE_READWRITE = 0x04;

  private const uint WM_SETTEXT = 0x000C;
  private const uint WM_GETTEXT = 0x000D;
  private const uint WM_GETTEXTLENGTH = 0x000E;
  private const uint WM_COMMAND = 0x0111;
  private const uint BM_CLICK = 0x00F5;

  private const uint LVM_GETITEMCOUNT = 0x1004;
  private const uint LVM_ENSUREVISIBLE = 0x1013;
  private const uint LVM_SETITEMSTATE = 0x102B;
  private const uint LVM_GETITEMSTATE = 0x102C;
  private const uint LVM_GETITEMTEXTW = 0x1073;
  private const uint LVIF_TEXT = 0x0001;
  private const uint LVIF_STATE = 0x0008;
  private const uint LVIS_FOCUSED = 0x0001;
  private const uint LVIS_SELECTED = 0x0002;

  [StructLayout(LayoutKind.Sequential)]
  private struct LVITEMW {
    public uint mask;
    public int iItem;
    public int iSubItem;
    public uint state;
    public uint stateMask;
    public IntPtr pszText;
    public int cchTextMax;
    public int iImage;
    public IntPtr lParam;
    public int iIndent;
    public int iGroupId;
    public uint cColumns;
    public IntPtr puColumns;
    public IntPtr piColFmt;
    public int iGroup;
  }

  [DllImport("user32.dll")]
  private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern IntPtr OpenProcess(uint access, bool inheritHandle, uint processId);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern IntPtr VirtualAllocEx(
    IntPtr hProcess, IntPtr lpAddress, UIntPtr dwSize, uint flAllocationType, uint flProtect);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern bool VirtualFreeEx(
    IntPtr hProcess, IntPtr lpAddress, UIntPtr dwSize, uint dwFreeType);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern bool WriteProcessMemory(
    IntPtr hProcess, IntPtr lpBaseAddress, IntPtr lpBuffer, UIntPtr nSize, out UIntPtr written);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern bool ReadProcessMemory(
    IntPtr hProcess, IntPtr lpBaseAddress, byte[] lpBuffer, UIntPtr nSize, out UIntPtr read);

  [DllImport("kernel32.dll", SetLastError = true)]
  private static extern bool CloseHandle(IntPtr hObject);

  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, string lParam);

  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  private static extern IntPtr SendMessage(IntPtr hWnd, uint msg, IntPtr wParam, StringBuilder lParam);

  [DllImport("user32.dll")]
  private static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);

  [DllImport("user32.dll")]
  private static extern bool SetForegroundWindow(IntPtr hWnd);

  [DllImport("user32.dll")]
  private static extern IntPtr GetParent(IntPtr hWnd);

  [DllImport("user32.dll")]
  private static extern int GetDlgCtrlID(IntPtr hWnd);

  [DllImport("user32.dll")]
  public static extern bool IsWindowVisible(IntPtr hWnd);

  public static string[] GetListViewItems(IntPtr lvHwnd) {
    int count = (int)SendMessage(lvHwnd, LVM_GETITEMCOUNT, IntPtr.Zero, IntPtr.Zero);
    if (count <= 0) return Array.Empty<string>();
    uint pid;
    GetWindowThreadProcessId(lvHwnd, out pid);
    IntPtr hProc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, false, pid);
    if (hProc == IntPtr.Zero) return Array.Empty<string>();

    const int maxChars = 512;
    int itemSize = Marshal.SizeOf(typeof(LVITEMW));
    int textBytes = maxChars * 2;
    IntPtr remoteMem = IntPtr.Zero;
    IntPtr localItem = IntPtr.Zero;
    try {
      remoteMem = VirtualAllocEx(
        hProc, IntPtr.Zero, (UIntPtr)(itemSize + textBytes), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
      if (remoteMem == IntPtr.Zero) return Array.Empty<string>();
      IntPtr remoteText = IntPtr.Add(remoteMem, itemSize);
      localItem = Marshal.AllocHGlobal(itemSize);
      byte[] textBuf = new byte[textBytes];
      var items = new List<string>(count);

      for (int i = 0; i < count; i++) {
        var lvi = new LVITEMW {
          mask = LVIF_TEXT,
          iItem = i,
          iSubItem = 0,
          pszText = remoteText,
          cchTextMax = maxChars
        };
        Marshal.StructureToPtr(lvi, localItem, false);
        UIntPtr written;
        if (!WriteProcessMemory(hProc, remoteMem, localItem, (UIntPtr)itemSize, out written)) {
          items.Add(string.Empty);
          continue;
        }
        int len = (int)SendMessage(lvHwnd, LVM_GETITEMTEXTW, (IntPtr)i, remoteMem);
        if (len <= 0) {
          items.Add(string.Empty);
          continue;
        }
        int bytesToRead = Math.Min(len * 2, textBytes);
        UIntPtr read;
        if (!ReadProcessMemory(hProc, remoteText, textBuf, (UIntPtr)bytesToRead, out read)) {
          items.Add(string.Empty);
          continue;
        }
        items.Add(Encoding.Unicode.GetString(textBuf, 0, (int)read).TrimEnd('\0'));
      }
      return items.ToArray();
    } finally {
      if (localItem != IntPtr.Zero) Marshal.FreeHGlobal(localItem);
      if (remoteMem != IntPtr.Zero) VirtualFreeEx(hProc, remoteMem, UIntPtr.Zero, MEM_RELEASE);
      CloseHandle(hProc);
    }
  }

  public static bool SelectListViewItem(IntPtr lvHwnd, int index) {
    uint pid;
    GetWindowThreadProcessId(lvHwnd, out pid);
    IntPtr hProc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, false, pid);
    if (hProc == IntPtr.Zero) return false;

    int itemSize = Marshal.SizeOf(typeof(LVITEMW));
    IntPtr remoteMem = IntPtr.Zero;
    IntPtr localItem = IntPtr.Zero;
    try {
      remoteMem = VirtualAllocEx(hProc, IntPtr.Zero, (UIntPtr)itemSize, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
      if (remoteMem == IntPtr.Zero) return false;
      localItem = Marshal.AllocHGlobal(itemSize);

      // Clear any previous selection across all items first.
      var clear = new LVITEMW {
        mask = LVIF_STATE,
        state = 0,
        stateMask = LVIS_SELECTED | LVIS_FOCUSED
      };
      Marshal.StructureToPtr(clear, localItem, false);
      UIntPtr written;
      WriteProcessMemory(hProc, remoteMem, localItem, (UIntPtr)itemSize, out written);
      SendMessage(lvHwnd, LVM_SETITEMSTATE, (IntPtr)(-1), remoteMem);

      SendMessage(lvHwnd, LVM_ENSUREVISIBLE, (IntPtr)index, IntPtr.Zero);

      var select = new LVITEMW {
        mask = LVIF_STATE,
        state = LVIS_SELECTED | LVIS_FOCUSED,
        stateMask = LVIS_SELECTED | LVIS_FOCUSED
      };
      Marshal.StructureToPtr(select, localItem, false);
      if (!WriteProcessMemory(hProc, remoteMem, localItem, (UIntPtr)itemSize, out written)) return false;
      SendMessage(lvHwnd, LVM_SETITEMSTATE, (IntPtr)index, remoteMem);

      uint state = (uint)SendMessage(lvHwnd, LVM_GETITEMSTATE, (IntPtr)index, (IntPtr)LVIS_SELECTED);
      return (state & LVIS_SELECTED) != 0;
    } finally {
      if (localItem != IntPtr.Zero) Marshal.FreeHGlobal(localItem);
      if (remoteMem != IntPtr.Zero) VirtualFreeEx(hProc, remoteMem, UIntPtr.Zero, MEM_RELEASE);
      CloseHandle(hProc);
    }
  }

  public static string SetEditText(IntPtr editHwnd, string text) {
    SendMessage(editHwnd, WM_SETTEXT, IntPtr.Zero, text);
    int len = (int)SendMessage(editHwnd, WM_GETTEXTLENGTH, IntPtr.Zero, IntPtr.Zero);
    var sb = new StringBuilder(len + 1);
    SendMessage(editHwnd, WM_GETTEXT, (IntPtr)(len + 1), sb);
    return sb.ToString();
  }

  public static void ClickButton(IntPtr dialogHwnd, IntPtr buttonHwnd) {
    SetForegroundWindow(dialogHwnd);
    PostMessage(buttonHwnd, BM_CLICK, IntPtr.Zero, IntPtr.Zero);
    Thread.Sleep(1000);
    if (IsWindowVisible(dialogHwnd)) {
      IntPtr parent = GetParent(buttonHwnd);
      int ctrlId = GetDlgCtrlID(buttonHwnd);
      if (parent != IntPtr.Zero && ctrlId > 0) {
        PostMessage(parent, WM_COMMAND, (IntPtr)ctrlId, buttonHwnd);
      }
    }
  }
}
'@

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
  try {
    foreach ($child in $element.FindAll($scope::Descendants, $any)) {
      $c = $child.Current
      Note "  $($c.ControlType.ProgrammaticName) name='$($c.Name)' id='$($c.AutomationId)' class='$($c.ClassName)'"
    }
  } catch {
    Note "  (dump failed: $($_.Exception.Message))"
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
    try {
      foreach ($top in $auto::RootElement.FindAll($scope::Children, $any)) {
        try {
          if ($top.Current.Name -match $pattern) { return $top }
          foreach ($inner in $top.FindAll($scope::Children, $any)) {
            try {
              $ic = $inner.Current
              if (($ic.ControlType -eq [System.Windows.Automation.ControlType]::Window -or $ic.ClassName -eq '#32770') -and $ic.Name -match $pattern) {
                return $inner
              }
            } catch {}
          }
        } catch {}
      }
    } catch {}
    Start-Sleep -Milliseconds 250
  }
  return $null
}

function Find-In($element, [scriptblock]$match) {
  try {
    foreach ($child in $element.FindAll($scope::Descendants, $any)) {
      try {
        if (& $match $child.Current) { return $child }
      } catch {}
    }
  } catch {}
  return $null
}

function Wait-In($element, [scriptblock]$match, [int]$seconds = 15) {
  $until = (Get-Date).AddSeconds($seconds)
  if ($until -gt $deadline) { $until = $deadline }
  while ((Get-Date) -lt $until) {
    $found = Find-In $element $match
    if ($found) { return $found }
    Start-Sleep -Milliseconds 250
  }
  return $null
}

function Invoke-Control($dialog, $control, [string]$label) {
  $pattern = $null
  if ($control.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
    Note "$label (UIA)"
    return
  }
  $btnHwnd = [IntPtr]$control.Current.NativeWindowHandle
  $dlgHwnd = [IntPtr]$dialog.Current.NativeWindowHandle
  if ($btnHwnd -eq [IntPtr]::Zero) { Fail "$label has no HWND and no InvokePattern" $dialog }
  [Win32DialogDriver]::ClickButton($dlgHwnd, $btnHwnd)
  Note "$label (Win32 HWND)"
}

$dialog = Wait-Window '^Print$'
if (-not $dialog) {
  Note 'FAIL: no Print dialog appeared; the top-level windows were:'
  foreach ($top in $auto::RootElement.FindAll($scope::Children, $any)) { Note "  '$($top.Current.Name)' class='$($top.Current.ClassName)'" }
  exit 1
}
Note "Print dialog: class '$($dialog.Current.ClassName)'"

$selected = $false
$lastItems = @()
$pickUntil = (Get-Date).AddSeconds(15)
if ($pickUntil -gt $deadline) { $pickUntil = $deadline }
while ((Get-Date) -lt $pickUntil -and -not $selected) {
  $item = Find-In $dialog { param($c) $c.ControlType -eq [System.Windows.Automation.ControlType]::ListItem -and $c.Name -eq 'Microsoft Print to PDF' }
  if ($item) {
    $selPattern = $null
    if ($item.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$selPattern)) {
      $selPattern.Select()
      $selected = $true
      Note 'selected Microsoft Print to PDF (UIA)'
      break
    }
  }
  $lv = Find-In $dialog { param($c) $c.ClassName -eq 'SysListView32' -and $c.NativeWindowHandle -ne 0 }
  if ($lv) {
    $lvHwnd = [IntPtr]$lv.Current.NativeWindowHandle
    [string[]]$items = [Win32DialogDriver]::GetListViewItems($lvHwnd)
    $lastItems = $items
    $idx = [Array]::IndexOf($items, 'Microsoft Print to PDF')
    if ($idx -ge 0) {
      if ([Win32DialogDriver]::SelectListViewItem($lvHwnd, $idx)) {
        $selected = $true
        Note "selected Microsoft Print to PDF (Win32 ListView idx=$idx; items=$($items -join ', '))"
        break
      }
    }
  }
  Start-Sleep -Milliseconds 250
}
if (-not $selected) {
  Note "ListView items seen: $($lastItems -join ', ')"
  Fail 'the Print dialog lists no "Microsoft Print to PDF"' $dialog
}
Start-Sleep -Milliseconds 500

$print = Wait-In $dialog { param($c) ($c.ControlType -eq [System.Windows.Automation.ControlType]::Button -or $c.ClassName -eq 'Button') -and ($c.Name -match '^&?Print$' -or $c.AutomationId -eq '1') } 10
if (-not $print) { Fail 'the Print dialog has no Print button' $dialog }
Invoke-Control $dialog $print 'pressed Print'

$save = Wait-Window '^Save Print Output As$'
if (-not $save) { Fail 'no "Save Print Output As" dialog appeared' $null }
$name = Wait-In $save { param($c) ($c.ControlType -eq [System.Windows.Automation.ControlType]::Edit -or $c.ClassName -eq 'Edit') -and $c.AutomationId -eq '1001' } 15
if (-not $name) {
  $name = Wait-In $save { param($c) ($c.ControlType -eq [System.Windows.Automation.ControlType]::Edit -or $c.ClassName -eq 'Edit') -and $c.AutomationId -eq '1148' } 5
}
if (-not $name) { Fail 'the save dialog has no file name field' $save }
$valPattern = $null
if ($name.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$valPattern)) {
  $valPattern.SetValue($Out)
  Note "set save path (UIA): $Out"
} else {
  $editHwnd = [IntPtr]$name.Current.NativeWindowHandle
  if ($editHwnd -eq [IntPtr]::Zero) { Fail 'the save dialog file name field has no HWND and no ValuePattern' $save }
  $readBack = [Win32DialogDriver]::SetEditText($editHwnd, $Out)
  Note "set save path (Win32 HWND): $readBack"
}
$button = Wait-In $save { param($c) ($c.ControlType -eq [System.Windows.Automation.ControlType]::Button -or $c.ClassName -eq 'Button') -and ($c.AutomationId -eq '1' -or $c.Name -match '^&?Save$') } 10
if (-not $button) { Fail 'the save dialog has no Save button' $save }
Invoke-Control $save $button "saved to $Out"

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
