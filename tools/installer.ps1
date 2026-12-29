# Build dist\Hihu-Setup.exe from target\release\hihu.exe with Inno Setup.
#
#   powershell -ExecutionPolicy Bypass -File tools\installer.ps1        # the installer
#   powershell -ExecutionPolicy Bypass -File tools\installer.ps1 -Test  # one that can't touch a real Hihu
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$iscc = @("$env:LOCALAPPDATA\Programs\Inno\ISCC.exe", "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 is not installed (https://jrsoftware.org/isinfo.php)' }
foreach ($f in 'target\release\hihu.exe', 'target\identity\resources.pri') {
    if (-not (Test-Path (Join-Path $root $f))) { throw "no $f (cargo build -p poni --release; tools\identity.ps1 register makes resources.pri)" }
}
$version = [regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([^"]+)"').Groups[1].Value
$opts = @("/DAppVersion=$version", '/Qp')
if ($Test) { $opts += '/DTestInstall' }
& $iscc @opts (Join-Path $root 'installer\hihu.iss')
if ($LASTEXITCODE) { throw "iscc failed ($LASTEXITCODE)" }
$out = Join-Path $root "dist\$(if ($Test) { 'Hihu-Setup-test' } else { 'Hihu-Setup' }).exe"
"$out  $((Get-Item $out).Length) bytes  SHA-256 $((Get-FileHash $out).Hash)"
