param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('teams', 'zoom', 'device-change', 'hotplug', 'permission-denied', 'smoke')]
    [string]$Scenario,
    [ValidateSet('auto', 'endpoint')][string]$Mode = 'auto',
    [ValidateRange(1, 180)][int]$Minutes = 30,
    [Parameter(Mandatory = $true)][ValidateNotNullOrEmpty()][string]$MeetingVersion,
    [Parameter(Mandatory = $true)][ValidateNotNullOrEmpty()][string]$Devices
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$exe = Join-Path $PSScriptRoot 'build\Release\s2_capture.exe'
if (-not (Test-Path $exe)) { throw 'Run spikes/S2/build.ps1 first.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$revision = & git -C $root rev-parse HEAD
if ($LASTEXITCODE -ne 0) { throw 'Cannot read the commit. Run inside the checked-out repository.' }
$buildInfo = Get-Content (Join-Path $PSScriptRoot 'build\build-info.json') -Raw | ConvertFrom-Json
if ($buildInfo.commit -ne $revision -or $buildInfo.exe_sha256 -ne (Get-FileHash $exe -Algorithm SHA256).Hash) {
    throw 'Build does not match this checkout. Run build.ps1 again.'
}
foreach ($entry in $buildInfo.source_hashes.PSObject.Properties) {
    if ($entry.Value -ne (Get-FileHash (Join-Path $PSScriptRoot $entry.Name) -Algorithm SHA256).Hash) {
        throw 'Source changed since build. Run build.ps1 again.'
    }
}
$dirty = @(& git -C $root status --porcelain --untracked-files=no)
if ($LASTEXITCODE -ne 0) { throw 'Cannot read Git status.' }
$os = Get-CimInstance Win32_OperatingSystem
$cpu = @(Get-CimInstance Win32_Processor)
$system = Get-CimInstance Win32_ComputerSystem
$windows = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$runId = (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [guid]::NewGuid().ToString('N').Substring(0, 8)
$result = Join-Path $PSScriptRoot "results\$runId-$Scenario-$Mode"
$null = New-Item -ItemType Directory -Path $result
$metadata = [ordered]@{
    schema_version = 1
    started_utc = [DateTime]::UtcNow.ToString('o')
    commit = $revision
    exe_sha256 = $buildInfo.exe_sha256
    source_hashes = $buildInfo.source_hashes
    tracked_changes = ($dirty.Count -gt 0)
    scenario = $Scenario
    requested_mode = $Mode
    requested_minutes = $Minutes
    windows_caption = $os.Caption
    windows_version = $os.Version
    windows_build = $os.BuildNumber
    windows_display_version = $windows.DisplayVersion
    windows_ubr = $windows.UBR
    architecture = $os.OSArchitecture
    cpu = @($cpu | ForEach-Object { $_.Name })
    logical_processors = $system.NumberOfLogicalProcessors
    memory_gb = [Math]::Round($system.TotalPhysicalMemory / 1GB, 2)
    meeting_version = $MeetingVersion
    devices = $Devices
    output_format = '16000 Hz mono float32, 320 samples/frame, metadata only'
    completed_utc = $null
    exit_code = $null
}
$metadataPath = Join-Path $result 'run.json'
$metadata | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 $metadataPath
Write-Host "Results: $result"
Write-Host 'Keep test audio playing. M inserts a marker; Q stops and saves. Do not close the window.'
& $exe $result ($Minutes * 60) $Mode
$captureExit = $LASTEXITCODE
$metadata.completed_utc = [DateTime]::UtcNow.ToString('o')
$metadata.exit_code = $captureExit
$metadata | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 $metadataPath
@'
Fill in before attaching the ZIP (no meeting content or personal data):
- Actual Windows release: Windows 10 22H2 / Windows 11 (release):
- Scenario and actions, with elapsed seconds or M marker order:
- Remote sound and mic deliberately active for the entire baseline? Any intentional silence?
- Device selected in Windows AND in Teams/Zoom (follow system default?):
- Number of default-device changes / unplug-plug cycles:
- Permission: which desktop mic switch was off? Was CAPTURE_PERMISSION_DENIED observed?
- Unexpected behavior / timing / whether the run was stopped early:
- Known gaps or reconnects >1000 ms (from CSV):
'@ | Set-Content -Encoding UTF8 (Join-Path $result 'notes.txt')
Write-Host "Capture exit code: $captureExit (0=data received, 2=missing source, 3=permission denied, 1=fatal). This is NOT an S2 pass verdict."
Write-Host "Fill in $result\notes.txt, then create a ZIP using the command in docs/spikes/S2.md."
if ($captureExit -ne 0) { exit $captureExit }
