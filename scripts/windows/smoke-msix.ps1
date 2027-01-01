# Run on a clean test account with the signed sideload copy installed.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PackageName)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$package = Get-AppxPackage -Name $PackageName
if (-not $package -or $package.Name -ne $PackageName) { throw 'Bay package not registered' }
$family = $package.PackageFamilyName
$exe = Join-Path $package.InstallLocation 'Bay.exe'
function Get-PackagedBay {
    Get-Process -Name Bay -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
}
if (Get-PackagedBay) { throw 'Quit the installed Bay package before testing' }
if ($env:BAY_DATA_DIR) { throw 'The Store check requires the default profile' }

# Normal Start menu activation first. A temporary profile would hide differences
# between the profile selected by chrome_elf and the one passed to renderers.
Start-Process explorer.exe -ArgumentList "shell:AppsFolder\$family!Bay"
$deadline = [DateTime]::UtcNow.AddSeconds(45)
$browser = $null
try {
    do {
        $browser = Get-PackagedBay | Where-Object { $_.MainWindowHandle -ne [IntPtr]::Zero } | Select-Object -First 1
        if ($browser) { break }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $deadline)
    if (-not $browser) { throw 'The installed MSIX did not open a window' }

    # Use this package's own execution alias for the second activation.
    $alias = Join-Path $env:LOCALAPPDATA "Microsoft\WindowsApps\$family\baybrowser.exe"
    & python (Join-Path $PSScriptRoot 'smoke_page.py') $alias
    if ($LASTEXITCODE) { throw 'The installed MSIX failed page navigation' }
    $browser.Refresh()
    if ($browser.HasExited -or -not $browser.Responding) { throw 'Bay stopped responding after navigation' }

    $renderers = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($browser.Id) AND Name = 'Bay.exe'" |
        Where-Object { $_.CommandLine -match '--type=renderer\b' })
    if (!$renderers.Count) { throw 'No live renderer in the original browser process' }
    $storeProfile = Join-Path $env:LOCALAPPDATA 'Bay\Store User Data'
    foreach ($renderer in $renderers) {
        if (!$renderer.CommandLine.Contains("--user-data-dir=`"$storeProfile`"")) {
            throw 'A renderer did not inherit the Store profile'
        }
    }
    Write-Output 'Installed Bay opened a window and rendered a page using the Store profile'
} finally {
    if ($browser -and !$browser.HasExited) {
        $browser.CloseMainWindow() | Out-Null
        $browser.WaitForExit(5000) | Out-Null
    }
}
