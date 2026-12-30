# Set Notifications up in an installed Hihu Island: registers its identity
# package (tools\identity.ps1) for the folder it was installed in. Started from
# the installer's last page or the app's Set up button.
$ErrorActionPreference = 'Stop'
# <app>\setup\tools\notifications.ps1
$app = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$exe = Join-Path $app 'hihu.exe'
try {
    if (-not (Test-Path $exe)) { throw "no hihu.exe in $app" }
    $key = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
    if ((Get-ItemProperty $key -ErrorAction SilentlyContinue).AllowDevelopmentWithoutDevLicense -ne 1) {
        "Notifications need Windows' Developer Mode, because Hihu Island has no paid certificate."
        'It also lets Windows install other apps that nobody has signed, so only turn it on if you are fine with that.'
        'Windows Settings opens now: switch Developer Mode on there if you want to.'
        Start-Process 'ms-settings:developers'
        Read-Host 'Then press Enter here (or close this window to leave it off)' | Out-Null
    }
    Add-Type @"
using System; using System.Runtime.InteropServices;
public static class HihuWindow {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
    # WM_CLOSE, as its Quit does.
    $w = [HihuWindow]::FindWindow('Hihu.Island', [NullString]::Value)
    if ($w -ne [IntPtr]::Zero) { [HihuWindow]::PostMessage($w, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }
    $t = [Diagnostics.Stopwatch]::StartNew()
    while ((Get-Process hihu -ErrorAction SilentlyContinue) -and $t.Elapsed.TotalSeconds -lt 10) { Start-Sleep -Milliseconds 200 }
    try { & (Join-Path $PSScriptRoot 'identity.ps1') register -ExeDir $app } finally { if (-not (Get-Process hihu -ErrorAction SilentlyContinue)) { Start-Process $exe } }
    'Done. Open Add-ons in Hihu, switch Notifications on, and allow it when Windows asks.'
} catch {
    "That didn't work: $_"
}
Read-Host 'Press Enter to close' | Out-Null
