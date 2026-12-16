$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$build = Join-Path $PSScriptRoot 'build'
& cmake -S $PSScriptRoot -B $build -G 'Visual Studio 17 2022' -A x64
if ($LASTEXITCODE -ne 0) { throw 'CMake configure failed. Install VS Build Tools 2022 + Windows SDK 10.0.20348 or newer.' }
& cmake --build $build --config Release
if ($LASTEXITCODE -ne 0) { throw 'Build failed. Send the terminal error with your report.' }
& ctest --test-dir $build -C Release --output-on-failure
if ($LASTEXITCODE -ne 0) { throw 'Metric tests failed; do not use this build for measurement.' }
$hashes = [ordered]@{}
foreach ($file in @('capture.cpp', 'metrics.h', 'metrics_test.cpp', 'CMakeLists.txt')) {
    $hashes[$file] = (Get-FileHash (Join-Path $PSScriptRoot $file) -Algorithm SHA256).Hash
}
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$revision = & git -C $root rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw 'Cannot record build revision.' }
[ordered]@{
    commit = $revision
    source_hashes = $hashes
    exe_sha256 = (Get-FileHash (Join-Path $build 'Release\s2_capture.exe') -Algorithm SHA256).Hash
} | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 (Join-Path $build 'build-info.json')
Write-Host 'Build and metric tests passed. Next: run.ps1 (see docs/spikes/S2.md).'
