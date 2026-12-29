# Runs the app and applies the changes of the code while it is open. More arguments go to `dx serve`.
# Needs dx 0.7.10 with https://github.com/DioxusLabs/dioxus/pull/5967 as dx-fixed.exe in the PATH, such as in
# ~/.cargo/bin: without that change every patch overflows the stack.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (-not (Get-Command dx-fixed -ErrorAction Ignore)) {
    throw 'dx-fixed not found in the PATH: build dx 0.7.10 with the change of the pull request 5967'
}

$names = '__CARGO_TEMPORARY_BUILD_DIR_NEW_LAYOUT_OPT_OUT', 'RUST_MIN_STACK'
$before = $names | ForEach-Object { [Environment]::GetEnvironmentVariable($_) }
$copy = $null
Push-Location $PSScriptRoot
try {
    cargo build -p shellgate
    # The app looks for shellgate.exe in its own folder, which dx empties at every full build.
    $cli = "$PSScriptRoot\target\debug\shellgate.exe"
    $copied = "$PSScriptRoot\target\dx\shellgate-app\debug\windows\app\shellgate.exe"
    $copy = Start-ThreadJob {
        while ($true) {
            if (-not (Test-Path $using:copied)) { Copy-Item $using:cli $using:copied -ErrorAction Ignore }
            Start-Sleep 1
        }
    }

    # dx does not know the new layout of the build folder, and an unoptimized dx needs a larger stack.
    $env:__CARGO_TEMPORARY_BUILD_DIR_NEW_LAYOUT_OPT_OUT = 1
    $env:RUST_MIN_STACK = 16MB
    # Both dx and build.rs add the icon.
    dx-fixed serve --hot-patch --windows --package shellgate-app --features gpui/hot-reload `
        --rustc-args=-Clink-arg=/force:multipleres @args
} finally {
    if ($copy) { Remove-Job $copy -Force }
    0..1 | ForEach-Object { Set-Item "env:$($names[$_])" $before[$_] }
    Pop-Location
}
