[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$AppPath,
    [ValidateRange(1, 120)][int]$StartupSeconds = 15
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$AppPath = (Resolve-Path $AppPath).Path
$directory = Split-Path $AppPath -Parent
$appManifest = Join-Path $directory 'app-manifest.json'
$engineManifest = Join-Path $directory 'engine-manifest.json'
if (Test-Path $appManifest) {
    & python (Join-Path $PSScriptRoot 'build-app.py') --verify $directory
    if ($LASTEXITCODE -ne 0) { throw 'GPUI application manifest validation failed' }
} elseif (Test-Path $engineManifest) {
    # Packaging retains engine provenance but removes the unsigned-input app manifest before signing.
    $engineRuntime = (Get-Content $engineManifest -Raw | ConvertFrom-Json).lock.runtime
    if ($engineRuntime -ne 'chrome-gpui') { throw "Unknown packaged engine runtime: $engineRuntime" }
}
# Signed packages no longer match the unsigned hashes. Check their required payload without expecting those hashes.
$required = @('chrome.dll', 'chrome_elf.dll', 'icudtl.dat', 'resources.pak', 'chrome_100_percent.pak',
    'chrome_200_percent.pak', 'v8_context_snapshot.bin', 'locales/en-US.pak', 'libEGL.dll', 'libGLESv2.dll',
    'd3dcompiler_47.dll', 'vk_swiftshader.dll', 'vk_swiftshader_icd.json', 'bay-cli/bay.exe', 'bay-cli/manifest.json')
foreach ($name in $required) {
    if (-not (Test-Path (Join-Path $directory $name))) { throw "Missing runtime file $name" }
}
$data = Join-Path ([IO.Path]::GetTempPath()) ('Bay-smoke-' + [guid]::NewGuid())
# Chromium's log, listed below for diagnosis.
$log = Join-Path $data 'chrome_debug.log'
$previousData = $env:BAY_DATA_DIR
$process = $null
try {
    $env:BAY_DATA_DIR = $data
    $arguments = @("--user-data-dir=`"$data`"", '--enable-logging', "--log-file=`"$log`"")
    $process = Start-Process -FilePath $AppPath -ArgumentList $arguments -WorkingDirectory $directory -PassThru
    $deadline = (Get-Date).AddSeconds($StartupSeconds)
    $windowAppeared = $false
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 250
        $process.Refresh()
        if ($process.HasExited) { throw "Bay exited during startup with code $($process.ExitCode)" }
        if ($process.MainWindowHandle -ne [IntPtr]::Zero) { $windowAppeared = $true; break }
    }
    if (-not $windowAppeared) { throw "Bay did not create a desktop window in $StartupSeconds seconds" }
    # Exercise the same navigation as the installed MSIX, with this scratch
    # profile explicitly selected on both invocations.
    & python (Join-Path $PSScriptRoot 'smoke_page.py') $AppPath "--user-data-dir=$data"
    if ($LASTEXITCODE) { throw 'The staged app failed page navigation' }
    $process.Refresh()
    if ($process.HasExited) { throw "Bay exited after creating its window: $($process.ExitCode)" }
    if (-not $process.Responding) { throw 'Bay stopped responding after navigation' }
    Write-Output 'The staged app opened a window and rendered the test page'
} finally {
    $env:BAY_DATA_DIR = $previousData
    if ($process) {
        $process.Refresh()
        if (-not $process.HasExited) {
            $process.CloseMainWindow() | Out-Null
            if (-not $process.WaitForExit(5000)) { Stop-Process -Id $process.Id -Force }
        }
    }
    if (Test-Path $log) {
        $errors = @(Select-String -Path $log -Pattern 'CONSOLE|:ERROR:|:FATAL:' | Select-Object -First 200)
        Write-Output "Bay logged $($errors.Count) errors and console messages (first 200):"
        foreach ($line in $errors) { Write-Output $line.Line }
    }
    # The profile lives outside an installed/user profile. Preserve it on failure
    # so Crashpad dumps and Chromium logs can be inspected.
    Write-Output "Smoke profile: $data"
}
