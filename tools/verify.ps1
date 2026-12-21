# Automated smoke check for desktop-app panel (ASCII only on purpose).
# Usage: powershell -ExecutionPolicy Bypass -File tools\verify.ps1 -Widgets 1
# Requires: target\release\desktop-app.exe built beforehand.

param(
    [int]$Widgets = 1,
    [int]$WaitMs = 1500
)

$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'target\release\desktop-app.exe'
$cfgDir = Join-Path $env:APPDATA 'desktop-app'
$cfgPath = Join-Path $cfgDir 'config.json'
$backupPath = Join-Path ([System.IO.Path]::GetTempPath()) ('desktop-app-config-backup-' + $PID + '.json')

$script:failed = 0
function Check {
    param([string]$Name, [bool]$Cond)
    if ($Cond) {
        Write-Host ("PASS: " + $Name)
    } else {
        Write-Host ("FAIL: " + $Name)
        $script:failed++
    }
}

function Write-Config {
    param([string]$Path, [int]$Count, [bool]$Hidden)
    $kinds = @('clock', 'calendar', 'tasks', 'apps', 'folder')
    $widgets = @()
    for ($i = 0; $i -lt $Count; $i++) {
        $kind = $kinds[$i % $kinds.Count]
        $options = [ordered]@{}
        switch ($kind) {
            'clock' { $options = [ordered]@{ seconds = $false; date = $true } }
            'tasks' { $options = [ordered]@{ items = @(
                        [ordered]@{ text = 'Task one'; done = $false },
                        [ordered]@{ text = 'Task two'; done = $true }
                    ) } }
            'apps' { $options = [ordered]@{ items = @(
                        [ordered]@{ name = 'notepad'; path = 'C:\Windows\notepad.exe' },
                        [ordered]@{ name = 'calc'; path = 'C:\Windows\System32\calc.exe' }
                    ) } }
            'folder' { $options = [ordered]@{
                        name = 'Tools'
                        items = @(
                            [ordered]@{ name = 'notepad'; path = 'C:\Windows\notepad.exe' },
                            [ordered]@{ name = 'calc'; path = 'C:\Windows\System32\calc.exe' }
                        )
                    } }
            default { $options = [ordered]@{} }
        }
        $widgets += [ordered]@{
            id = $i + 1
            kind = $kind
            x = 0
            y = 0
            w = 0
            h = 0
            color = 2302761
            topmost = $false
            options = $options
        }
    }
    $cfg = [ordered]@{
        widgets = $widgets
        next_id = $Count + 1
        panel = [ordered]@{ margin_percent = 15; hidden = $Hidden }
    }
    $json = $cfg | ConvertTo-Json -Depth 10
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir -Force | Out-Null }
    [System.IO.File]::WriteAllText($Path, $json, (New-Object System.Text.UTF8Encoding($false)))
}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class WinProbe {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hWnd, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rc);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtrW(IntPtr hWnd, int idx);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int idx);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr hWnd, uint cmd);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }

    public static IntPtr FindWindow(uint pid, string cls) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr h, IntPtr l) {
            uint p;
            GetWindowThreadProcessId(h, out p);
            if (p != pid) return true;
            StringBuilder sb = new StringBuilder(256);
            GetClassNameW(h, sb, sb.Capacity);
            if (sb.ToString() == cls) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@

[void][WinProbe]::SetProcessDPIAware()
$GW_HWNDNEXT = 2

$hadBackup = $false
$proc = $null
$exitCode = 1

try {
    if (-not (Test-Path $exe)) {
        throw ("Executable not found: " + $exe)
    }

    # 1. Backup the user's config.
    if (Test-Path $cfgPath) {
        Copy-Item -Path $cfgPath -Destination $backupPath -Force
        $hadBackup = $true
        Write-Host "INFO: existing config backed up"
    } else {
        Write-Host "INFO: no existing config"
    }

    # 2. Write the test config.
    Write-Config -Path $cfgPath -Count $Widgets -Hidden $false
    Write-Host ("INFO: test config with {0} widget(s) written" -f $Widgets)

    # 3. Launch the app.
    $proc = Start-Process -FilePath $exe -PassThru
    Start-Sleep -Milliseconds $WaitMs

    # 4. Process must still be alive.
    $alive = -not $proc.HasExited
    Check "process is running" $alive

    $procId = [uint32]$proc.Id
    $panel = [WinProbe]::FindWindow($procId, 'DESKTOPAPP_PANEL')
    $manager = [WinProbe]::FindWindow($procId, 'DESKTOPAPP_MANAGER')

    Check "DESKTOPAPP_PANEL window exists" ($panel -ne [IntPtr]::Zero)

    if ($panel -ne [IntPtr]::Zero) {
        Check "panel is visible" ([WinProbe]::IsWindowVisible($panel))

        $rc = New-Object WinProbe+RECT
        [void][WinProbe]::GetWindowRect($panel, [ref]$rc)
        $sw = [WinProbe]::GetSystemMetrics(0)
        $sh = [WinProbe]::GetSystemMetrics(1)
        $ex = [int]($sw * 15 / 100)
        $ey = [int]($sh * 15 / 100)
        $ew = $sw - 2 * $ex
        $eh = $sh - 2 * $ey
        $tol = 4
        $geomOk = ([Math]::Abs($rc.Left - $ex) -le $tol) -and
                  ([Math]::Abs($rc.Top - $ey) -le $tol) -and
                  ([Math]::Abs(($rc.Right - $rc.Left) - $ew) -le $tol) -and
                  ([Math]::Abs(($rc.Bottom - $rc.Top) - $eh) -le $tol)
        Write-Host ("INFO: panel rect=({0},{1})-({2},{3}) expected=({4},{5})-({6},{7})" -f `
            $rc.Left, $rc.Top, $rc.Right, $rc.Bottom, $ex, $ey, ($ex + $ew), ($ey + $eh))
        Check "panel rect is 15%/70% of screen (+/-4px)" $geomOk

        $style = [int64][WinProbe]::GetWindowLongPtrW($panel, -20)
        $WS_EX_TOPMOST = 0x00000008
        $WS_EX_TOOLWINDOW = 0x00000080
        $WS_EX_NOACTIVATE = 0x08000000
        Check "panel exstyle has WS_EX_NOACTIVATE (0x08000000)" (($style -band $WS_EX_NOACTIVATE) -ne 0)
        Check "panel exstyle has no WS_EX_TOPMOST (0x00000008)" (($style -band $WS_EX_TOPMOST) -eq 0)
        Check "panel exstyle has WS_EX_TOOLWINDOW (0x00000080)" (($style -band $WS_EX_TOOLWINDOW) -ne 0)

        $below = [WinProbe]::GetWindow($panel, $GW_HWNDNEXT)
        $belowClass = ''
        if ($below -ne [IntPtr]::Zero) {
            $sb = New-Object System.Text.StringBuilder 256
            [void][WinProbe]::GetClassNameW($below, $sb, $sb.Capacity)
            $belowClass = $sb.ToString()
        }
        Check "panel sits just above the desktop in z-order" (($belowClass -eq 'Progman') -or ($belowClass -eq 'WorkerW'))
    }

    if ($Widgets -gt 0) {
        Check "DESKTOPAPP_MANAGER window does not exist" ($manager -eq [IntPtr]::Zero)
    } else {
        Check "DESKTOPAPP_MANAGER window exists for empty config" ($manager -ne [IntPtr]::Zero)
    }

    if ($script:failed -eq 0) {
        $exitCode = 0
    }
} catch {
    Write-Host ("FAIL: exception: " + $_.Exception.Message)
    $exitCode = 1
} finally {
    # 5. Stop the app.
    if ($null -ne $proc) {
        try {
            if (-not $proc.HasExited) {
                Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                Start-Sleep -Milliseconds 300
            }
        } catch { }
    }

    # 6. Restore the user's config.
    try {
        if ($hadBackup) {
            Copy-Item -Path $backupPath -Destination $cfgPath -Force
            Remove-Item -Path $backupPath -Force -ErrorAction SilentlyContinue
            Write-Host "INFO: user config restored"
        } else {
            if (Test-Path $cfgPath) {
                Remove-Item -Path $cfgPath -Force -ErrorAction SilentlyContinue
            }
            Write-Host "INFO: test config removed"
        }
    } catch {
        Write-Host ("FAIL: could not restore config: " + $_.Exception.Message)
        $exitCode = 1
    }
}

if ($exitCode -eq 0) {
    Write-Host "RESULT: PASS"
} else {
    Write-Host "RESULT: FAIL"
}
exit $exitCode
