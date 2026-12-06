#Requires -RunAsAdministrator
[CmdletBinding(SupportsShouldProcess = $true)]
param()

$ErrorActionPreference = 'Stop'
$registryPath = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe'
$ownerName = 'RustTaskManager.Debugger'
$mutex = [Threading.Mutex]::new($false, 'Global\RustTaskManager.SystemEntry')
$acquired = $false
$baseKey = $null
$entryKey = $null
try {
    try {
        $acquired = $mutex.WaitOne(5000)
    } catch [Threading.AbandonedMutexException] {
        $acquired = $true
    }
    if (-not $acquired) { throw 'Another instance is changing the Task Manager entry.' }
    $baseKey = [Microsoft.Win32.RegistryKey]::OpenBaseKey(
        [Microsoft.Win32.RegistryHive]::LocalMachine,
        [Microsoft.Win32.RegistryView]::Registry64
    )
    $entryKey = $baseKey.OpenSubKey($registryPath, $true)
    if ($null -eq $entryKey) {
        Write-Output 'No Task Manager replacement is registered.'
        return
    }
    $readOptions = [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames
    $debugger = $entryKey.GetValue('Debugger', $null, $readOptions)
    $owner = $entryKey.GetValue($ownerName, $null, $readOptions)
    if ($null -eq $debugger) {
        Write-Output 'No Task Manager replacement is registered.'
        return
    }
    if ($debugger -isnot [string] -or $owner -isnot [string] -or
        -not [String]::Equals($debugger, $owner, [StringComparison]::Ordinal) -or
        $debugger -notmatch '^"[^"]+\.exe" --system-task-manager$') {
        throw 'The current replacement is not owned by Rust Task Manager. Nothing was changed.'
    }
    if ($PSCmdlet.ShouldProcess('Windows Task Manager entry', 'Remove the Rust Task Manager replacement')) {
        $entryKey.DeleteValue('Debugger', $false)
        $entryKey.DeleteValue($ownerName, $false)
        Write-Output 'Rust Task Manager replacement removed. Other settings were preserved.'
    }
} finally {
    if ($null -ne $entryKey) { $entryKey.Dispose() }
    if ($null -ne $baseKey) { $baseKey.Dispose() }
    if ($acquired) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
