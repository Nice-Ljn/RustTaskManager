param([int]$TargetProcess, [ValidateSet('inspect','startup','processes')][string]$Page='inspect', [switch]$Columns, [int]$IoProcess=0, [switch]$DiskOnly)
# Read-only data probe: switches pages, visible columns and resource units.
# Never launches taskmgr, edits IFEO, or invokes process/startup actions.
$ErrorActionPreference = 'Stop'
$reportPath = Join-Path $PSScriptRoot "../../output/task-manager/verification/native-$Page.json"
if ($DiskOnly) {
    $reportPath = Join-Path $PSScriptRoot "../../output/task-manager/verification/native-disk.json"
}
$reportPath = [IO.Path]::GetFullPath($reportPath)
$report = [ordered]@{ page=$Page; pid=$TargetProcess; time=[DateTime]::Now.ToString('o'); windows=@(); elements=@(); error=$null }
try {
    $process = Get-Process -Id $TargetProcess -ErrorAction Stop
    if ($process.Path -ine (Join-Path $env:SystemRoot 'System32/Taskmgr.exe')) { throw 'Target is not the original System32 Taskmgr.exe' }
    if ($DiskOnly) {
        $ioFixture = Get-Process -Id $IoProcess -ErrorAction Stop
        if ($ioFixture.Path -ine (Join-Path $env:SystemRoot 'System32/curl.exe')) {
            throw 'The bounded disk workload is no longer running'
        }
    }
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class NativeTaskProbe {
  delegate bool Callback(IntPtr h, IntPtr p);
  [DllImport("user32")] static extern bool EnumWindows(Callback callback, IntPtr p);
  [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder b, int n);
  [DllImport("user32")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32")] public static extern bool ShowWindowAsync(IntPtr h, int mode);
  [DllImport("user32")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
  [DllImport("user32")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("kernel32")] public static extern ulong GetTickCount64();
  [DllImport("user32")] public static extern bool SetProcessDPIAware();
  [DllImport("user32")] public static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32")] static extern IntPtr SendMessage(IntPtr h,uint m,IntPtr wp,IntPtr lp);
  [DllImport("user32")] public static extern int GetMenuItemCount(IntPtr menu);
  [DllImport("user32",CharSet=CharSet.Unicode)] static extern int GetMenuString(IntPtr menu,uint item,StringBuilder text,int size,uint flags);
  [DllImport("user32")] public static extern uint GetMenuState(IntPtr menu,uint item,uint flags);
  [DllImport("user32")] public static extern bool GetMenuItemRect(IntPtr h,IntPtr menu,uint item,out Rect r);
  [DllImport("user32")] public static extern IntPtr GetSubMenu(IntPtr menu,int pos);
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
  public static IntPtr[] Windows(uint pid) {
    var list=new List<IntPtr>();
    EnumWindows((h,p)=>{ uint owner; GetWindowThreadProcessId(h,out owner); var b=new StringBuilder(256); GetClassName(h,b,256);
      if(owner==pid && b.ToString()=="TaskManagerWindow")list.Add(h); return true;},IntPtr.Zero);
    return list.ToArray();
  }
  public static IntPtr Popup(uint pid) {
    IntPtr found=IntPtr.Zero;
    EnumWindows((h,p)=>{ uint owner; GetWindowThreadProcessId(h,out owner); var b=new StringBuilder(256); GetClassName(h,b,256);
      if(owner==pid && b.ToString()=="#32768" && IsWindowVisible(h))found=h; return true;},IntPtr.Zero);
    return found;
  }
  public static IntPtr Menu(IntPtr popup) { return SendMessage(popup,0x01E1,IntPtr.Zero,IntPtr.Zero); }
  public static string MenuText(IntPtr menu,uint pos) { var b=new StringBuilder(512); GetMenuString(menu,pos,b,512,0x400); return b.ToString(); }
}
'@
    [void][NativeTaskProbe]::SetProcessDPIAware()
    function Menu-Index($menu,[string]$label) {
        for ($i=0; $i -lt [NativeTaskProbe]::GetMenuItemCount($menu); $i++) {
            if ([NativeTaskProbe]::MenuText($menu,$i).Contains($label)) { return $i }
        }
        return -1
    }
    function Menu-Point($menu,$i,[bool]$click) {
        $r=[NativeTaskProbe+Rect]::new()
        if ($i -lt 0 -or ![NativeTaskProbe]::GetMenuItemRect([IntPtr]::Zero,$menu,$i,[ref]$r)) { throw 'Requested resource menu item unavailable' }
        [void][NativeTaskProbe]::SetCursorPos(($r.Left+30),[int](($r.Top+$r.Bottom)/2))
        if ($click) {
            [NativeTaskProbe]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
            [NativeTaskProbe]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
        }
        Start-Sleep -Milliseconds 500
    }
    function Capture($root) {
        @($root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition) | Select-Object -First 1800 | ForEach-Object {
            $c=$_.Current
            [ordered]@{ name=$c.Name; id=$c.AutomationId; type=$c.ControlType.ProgrammaticName; class=$c.ClassName; enabled=$c.IsEnabled; offscreen=$c.IsOffscreen; handle=$c.NativeWindowHandle }
        })
    }
    $handles = @([NativeTaskProbe]::Windows($TargetProcess))
    if ($handles.Count -ne 1) { throw 'Expected one original Task Manager window' }
    $report.windows = @($handles | ForEach-Object { [ordered]@{ handle=$_.ToInt64(); visible=[NativeTaskProbe]::IsWindowVisible($_) } })
    foreach ($handle in $handles) {
        [void][NativeTaskProbe]::ShowWindowAsync($handle,9)
        Start-Sleep -Milliseconds 800
        $root = [Windows.Automation.AutomationElement]::FromHandle($handle)
        if ($Page -ne 'inspect') {
            $label = if ($Page -eq 'startup') { -join ([char[]](0x542f,0x52a8,0x5e94,0x7528)) } else { -join ([char[]](0x8fdb,0x7a0b)) }
            $all = $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
            $found = $false
            foreach ($e in $all) {
                $name = $e.Current.Name
                if ($name -eq $label -or ($Page -eq 'startup' -and $name -eq 'Startup apps') -or ($Page -eq 'processes' -and $name -eq 'Processes')) {
                    $pattern = $null
                    if ($e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern,[ref]$pattern)) { $pattern.Select(); $found=$true; break }
                    if ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)) { $pattern.Invoke(); $found=$true; break }
                }
            }
            $report.page_selected = $found
            Start-Sleep -Milliseconds 800
        }
        $all = $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
        if ($Page -eq 'processes' -and $IoProcess -gt 0) {
            $edit=$all | Where-Object { $_.Current.AutomationId -eq 'TextBox' -and $_.Current.ControlType -eq [Windows.Automation.ControlType]::Edit } | Select-Object -First 1
            $value=$edit.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
            $oldSearch=$value.Current.Value
            $value.SetValue($IoProcess.ToString())
            Start-Sleep -Seconds 2
            $report.values=Capture $root
            $report.resource_menus=@()
            $report.after_resource_choice=@()
            $labels=@((-join [char[]](0x78c1,0x76d8)),(-join [char[]](0x7f51,0x7edc)))
            if ($DiskOnly) { $labels = @($labels[0]) }
            foreach ($label in $labels) {
                $all=$root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
                $row=$all | Where-Object { $_.Current.ClassName -eq 'TmViewItemSelector' } | Select-Object -First 1
                if ($null -eq $row) { throw 'No matching process row' }
                $headers=@($all | Where-Object { $_.Current.ClassName -eq 'TmColHeaderItem' })
                $cells=@($row.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.ClassName -eq 'TmRowTextElement' })
                $column=-1
                for($h=0;$h -lt $headers.Count;$h++) { if($headers[$h].Current.Name.StartsWith($label)) { $column=$h } }
                if($column -ge 0 -and $column -lt $cells.Count -and $cells[$column].Current.Name.EndsWith('%')) { continue }
                [void][NativeTaskProbe]::SetForegroundWindow($handle)
                $b=$row.Current.BoundingRectangle
                [void][NativeTaskProbe]::SetCursorPos([int]($b.Left+40),[int]($b.Top+$b.Height/2))
                [NativeTaskProbe]::mouse_event(8,0,0,0,[UIntPtr]::Zero)
                [NativeTaskProbe]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
                Start-Sleep -Milliseconds 400
                $menu=[NativeTaskProbe]::Menu([NativeTaskProbe]::Popup($TargetProcess))
                $ix=Menu-Index $menu (-join [char[]](0x8d44,0x6e90,0x503c))
                Menu-Point $menu $ix $false
                $sub=[NativeTaskProbe]::GetSubMenu($menu,$ix)
                $ix=Menu-Index $sub $label
                Menu-Point $sub $ix $false
                $leaf=[NativeTaskProbe]::GetSubMenu($sub,$ix)
                $options=@()
                for($j=0;$j -lt [NativeTaskProbe]::GetMenuItemCount($leaf);$j++) {
                    $options+= [ordered]@{name=[NativeTaskProbe]::MenuText($leaf,$j);state=[NativeTaskProbe]::GetMenuState($leaf,$j,0x400)}
                }
                $report.resource_menus += [ordered]@{resource=$label;options=$options}
                $ix=Menu-Index $leaf (-join [char[]](0x767e,0x5206,0x6bd4))
                Menu-Point $leaf $ix $true
                Start-Sleep -Seconds 1
                $report.after_resource_choice+= [ordered]@{resource=$label;elements=@(Capture $root)}
            }
            $report.io_pid = $IoProcess
            $report.percent_samples = @()
            $report.sample_times_ms = @()
            if ($DiskOnly) { Start-Sleep -Seconds 7 }
            $sampleCount = if ($DiskOnly) { 12 } else { 4 }
            for ($sample = 0; $sample -lt $sampleCount; $sample++) {
                Start-Sleep -Seconds 1
                $begin = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
                $report.percent_samples += ,@(Capture $root)
                $end = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
                $report.sample_times_ms += [ordered]@{begin=$begin; end=$end}
            }
            $value.SetValue($oldSearch)
            if ($DiskOnly) { continue }
            $startupNav=$root.FindFirst([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty,'Startup AppsItem'))
            $startupNav.GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select()
            Start-Sleep -Seconds 1
            $report.startup_after_refresh=Capture $root
        }
        if ($Columns -and $Page -eq 'startup') {
            foreach ($wanted in @('TmColStartupDiskUsage','TmColStartupCpuUsage')) {
                # Use only the column-selection context menu, never row menus.
                $header = $all | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::HeaderItem } | Select-Object -First 1
                if ($null -eq $header) { break }
                [void][NativeTaskProbe]::SetForegroundWindow($handle)
                $b = $header.Current.BoundingRectangle
                [void][NativeTaskProbe]::SetCursorPos([int]($b.Left+10),[int]($b.Top+$b.Height/2))
                [NativeTaskProbe]::mouse_event(8,0,0,0,[UIntPtr]::Zero)
                [NativeTaskProbe]::mouse_event(16,0,0,0,[UIntPtr]::Zero)
                Start-Sleep -Milliseconds 300
                $popup = [NativeTaskProbe]::Popup($TargetProcess)
                $menu = [NativeTaskProbe]::Menu($popup)
                $report.menu = @()
                $choice = -1
                for ($i=0; $i -lt [NativeTaskProbe]::GetMenuItemCount($menu); $i++) {
                    $name = [NativeTaskProbe]::MenuText($menu,$i)
                    $state = [NativeTaskProbe]::GetMenuState($menu,$i,0x400)
                    $report.menu += [ordered]@{name=$name; state=$state}
                    if (($wanted -eq 'TmColStartupDiskUsage' -and $name -like '*I/O*') -or ($wanted -eq 'TmColStartupCpuUsage' -and $name -like '*CPU*')) {
                        if (($state -band 8) -eq 0) { $choice=$i }
                    }
                }
                $report.header_bounds = $b.ToString()
                Add-Type -AssemblyName System.Drawing
                $rect = [NativeTaskProbe+Rect]::new()
                if ([NativeTaskProbe]::GetWindowRect($handle,[ref]$rect)) {
                    $image = [Drawing.Bitmap]::new($rect.Right-$rect.Left,$rect.Bottom-$rect.Top)
                    $graphics = [Drawing.Graphics]::FromImage($image)
                    $graphics.CopyFromScreen($rect.Left,$rect.Top,0,0,$image.Size)
                    $image.Save([IO.Path]::ChangeExtension($reportPath,'png'))
                    $graphics.Dispose(); $image.Dispose()
                }
                Add-Type -AssemblyName System.Windows.Forms
                if ($choice -ge 0) {
                    $itemRect=[NativeTaskProbe+Rect]::new()
                    if ([NativeTaskProbe]::GetMenuItemRect([IntPtr]::Zero,$menu,$choice,[ref]$itemRect)) {
                        [void][NativeTaskProbe]::SetCursorPos(($itemRect.Left+20),[int](($itemRect.Top+$itemRect.Bottom)/2))
                        [NativeTaskProbe]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
                        [NativeTaskProbe]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
                    }
                } else { [Windows.Forms.SendKeys]::SendWait('{ESC}') }
                Start-Sleep -Milliseconds 500
                $all=$root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
            }
        }
        $report.elements = @($all | Select-Object -First 1800 | ForEach-Object {
            $c=$_.Current
            [ordered]@{ name=$c.Name; id=$c.AutomationId; type=$c.ControlType.ProgrammaticName; class=$c.ClassName; enabled=$c.IsEnabled; offscreen=$c.IsOffscreen; handle=$c.NativeWindowHandle }
        })
        $report.descendant_count=$all.Count
    }
    if (-not $DiskOnly) {
        $report.boot_utc = [DateTime]::UtcNow.AddMilliseconds(-[double][NativeTaskProbe]::GetTickCount64()).ToString('o')
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
        $dir = Join-Path $env:SystemRoot 'System32/WDI/LogFiles/StartupInfo'
        $files = @(Get-ChildItem -LiteralPath $dir -Filter ($sid+'_StartupInfo*.xml') | Sort-Object LastWriteTimeUtc -Descending)
        $report.diagnostic_files = @($files | Select-Object -First 5 | ForEach-Object { [ordered]@{ name=$_.Name; modified_utc=$_.LastWriteTimeUtc.ToString('o'); bytes=$_.Length } })
        if ($files.Count -gt 0) {
            [xml]$xml = [IO.File]::ReadAllText($files[0].FullName)
            $report.diagnostic_root = $xml.DocumentElement.LocalName
            $report.diagnostic_root_attributes = @($xml.DocumentElement.Attributes | ForEach-Object { $_.Name+'='+$_.Value })
            $report.diagnostic_top_fields = @($xml.DocumentElement.ChildNodes | Select-Object -First 4 | ForEach-Object { [ordered]@{name=$_.LocalName; fields=@($_.ChildNodes | ForEach-Object { $_.LocalName })} })
        }
    }
} catch { $report.error=$_.Exception.Message }
finally {
    if ($null -ne $value -and $null -ne $oldSearch) { try { $value.SetValue($oldSearch) } catch {} }
}
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($reportPath)) | Out-Null
[IO.File]::WriteAllText($reportPath,($report | ConvertTo-Json -Depth 6),[Text.UTF8Encoding]::new($false))
if ($report.error) { exit 1 }
