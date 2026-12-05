# The Rust wire shard already runs these packages' regular suites.
# Exercise its additional, ignored native browser acceptance on Windows.
$ErrorActionPreference = 'Stop'

$chrome = @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:LOCALAPPDATA) |
    Where-Object { $_ } |
    ForEach-Object { Join-Path $_ 'Google/Chrome/Application/chrome.exe' } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Select-Object -First 1
if (!$chrome) {
    $chrome = (Get-Command chrome.exe -ErrorAction SilentlyContinue).Source
}
if (!$chrome) {
    Write-Host 'Chrome is unavailable on this runner. Native document rendering still requires Windows acceptance.'
    exit 0
}

$env:PLUR1BUS_CHROMIUM_BIN = $chrome
$env:PLUR1BUS_NODE = (Get-Command node.exe).Source
& cargo test --locked -p plur1bus-documents --test native_browser -- --ignored --test-threads=1
exit $LASTEXITCODE
