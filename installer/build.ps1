# Builds the installer in target/installer. Needs Inno Setup 6.3 or later: winget install JRSoftware.InnoSetup
param([string]$Iscc = (Get-Command ISCC.exe, "$env:LOCALAPPDATA\Programs\Inno Setup *\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup *\ISCC.exe", "$env:ProgramFiles\Inno Setup *\ISCC.exe" -ErrorAction Ignore |
        Select-Object -First 1 -ExpandProperty Source))

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (-not $Iscc) { throw 'Inno Setup not found: winget install JRSoftware.InnoSetup' }

Push-Location (Join-Path $PSScriptRoot ..)
try {
    # The programs must not need the Visual C++ runtime, which may be missing.
    cargo build --release --locked --config "build.rustflags=['-Ctarget-feature=+crt-static']"
    $version = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages[0].version
    & $Iscc /Qp "/DAppVersion=$version" "/DPrograms=$PWD\target\release" installer\shellgate.iss
    Get-Item "target\installer\shellgate-$version-setup.exe"
} finally {
    Pop-Location
}
