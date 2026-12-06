[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+(\.\d+)?$')][string]$Version,
    [string]$AppDirectory,
    [string]$OutputDirectory,
    [ValidateSet('stable', 'beta')][string]$Channel = 'beta',
    [string]$FeedUrl = $env:BAY_WINDOWS_UPDATE_FEED,
    [string]$DownloadBaseUrl = $env:BAY_WINDOWS_DOWNLOAD_BASE,
    [switch]$Unsigned,
    # An MSIX for the Microsoft Store (scripts/windows/msix.py) instead of the installer. The Store signs it.
    [switch]$Msix
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
if ($Msix) { $Unsigned = $true }
if (-not $AppDirectory) { $AppDirectory = Join-Path $repo 'dist/windows-app' }
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $repo 'dist/windows' }
$AppDirectory = (Resolve-Path $AppDirectory).Path
if (-not (Test-Path (Join-Path $AppDirectory 'Bay.exe'))) { throw "Missing Bay.exe in $AppDirectory" }
if (-not (Test-Path (Join-Path $AppDirectory 'chrome.dll'))) { throw 'Stage the verified Chrome engine artifact before packaging' }
# A GPUI build (build-app.py --runtime gpui) links its UI into the browser and stages no web UI.
$appManifest = Join-Path $AppDirectory 'app-manifest.json'
$runtime = 'webui'
if (Test-Path $appManifest) {
    $declared = (Get-Content $appManifest -Raw | ConvertFrom-Json).PSObject.Properties['runtime']
    if ($declared) { $runtime = $declared.Value }
}
if ($runtime -ne 'gpui' -and -not (Test-Path (Join-Path $AppDirectory 'bay-ui/index.html'))) { throw 'Build and stage the Bay web UI before packaging' }
if ($env:BAY_SIGNING_CERT_SHA1 -and $env:BAY_SIGNING_CERT_SHA1 -notmatch '^[a-fA-F0-9]{40}$') { throw 'BAY_SIGNING_CERT_SHA1 must be a certificate thumbprint' }
if (-not $Unsigned -and -not $env:BAY_SIGNING_CERT_SHA1 -and -not $env:BAY_SIGNING_DLIB) {
    throw 'Configure BAY_SIGNING_CERT_SHA1 or BAY_SIGNING_DLIB and BAY_SIGNING_METADATA, or pass -Unsigned for local testing'
}
if ($FeedUrl -and ([uri]$FeedUrl).Scheme -ne 'https') { throw 'FeedUrl must use HTTPS' }
if ($DownloadBaseUrl -and ([uri]$DownloadBaseUrl).Scheme -ne 'https') { throw 'DownloadBaseUrl must use HTTPS' }
function Find-SdkTool([string]$name) {
    $command = Get-Command $name -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
    $sdk = Get-ChildItem (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin') -Directory -ErrorAction SilentlyContinue |
        Sort-Object { try { [version]$_.Name } catch { [version]'0.0' } } -Descending |
        Where-Object { Test-Path (Join-Path $_.FullName "x64/$name") } | Select-Object -First 1
    if (-not $sdk) { throw "Install the Windows SDK or add $name to PATH" }
    return Join-Path $sdk.FullName "x64/$name"
}
if ($Msix) {
    $makeappx = Find-SdkTool 'makeappx.exe'
    $makepri = Find-SdkTool 'makepri.exe'
} else {
    $compiler = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if (-not $compiler) {
        $inno = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'
        if (-not (Test-Path $inno)) { throw 'Install Inno Setup 6 or add ISCC.exe to PATH' }
        $compilerPath = $inno
    } else { $compilerPath = $compiler.Source }
}
$stage = Join-Path ([IO.Path]::GetTempPath()) ('Bay-package-' + [guid]::NewGuid())
New-Item $stage -ItemType Directory | Out-Null
New-Item $OutputDirectory -ItemType Directory -Force | Out-Null
$OutputDirectory = (Resolve-Path $OutputDirectory).Path
try {
    Copy-Item (Join-Path $AppDirectory '*') $stage -Recurse
    # Verify the exact copied runtime and its WebUI or GPUI payload before adding release files or
    # changing PE resources/signatures. The build manifest covers unsigned input.
    & python (Join-Path $PSScriptRoot 'build-app.py') --verify $stage
    if ($LASTEXITCODE -ne 0) { throw 'Staged application manifest validation failed' }
    Remove-Item (Join-Path $stage 'app-manifest.json')
    Copy-Item (Join-Path $repo 'LICENSE'), (Join-Path $repo 'NOTICE') $stage
    Copy-Item (Join-Path $repo 'packaging/windows/licenses') $stage -Recurse
    # Keep debugging symbols separate from the downloadable application.
    Get-ChildItem $stage -Filter '*.pdb' -Recurse | Remove-Item
    # The engine's output folder also holds its build tools, test programs and
    # size reports. Only these programs ship; the GPU fallbacks stay.
    $programs = 'Bay.exe', 'chrome_proxy.exe', 'chrome_pwa_launcher.exe', 'elevated_tracing_service.exe', 'elevation_service.exe', 'notification_helper.exe'
    Get-ChildItem $stage -Filter '*.exe' -File | Where-Object Name -NotIn $programs | Remove-Item
    Get-ChildItem $stage -Filter '*.pak.info' -Recurse | Remove-Item
    foreach ($unused in 'msdia140.dll', 'symsrv.dll', 'VkICD_mock_icd.dll', 'VkLayer_khronos_validation.dll') {
        Remove-Item (Join-Path $stage $unused) -ErrorAction SilentlyContinue
    }
    Copy-Item (Join-Path $repo 'packaging/windows/update.ps1') $stage
    $signArgs = @('/fd', 'SHA256', '/tr', 'http://timestamp.digicert.com', '/td', 'SHA256')
    if (-not $Unsigned) {
        $signtool = (Get-Command signtool.exe -ErrorAction Stop).Source
        if ($env:BAY_SIGNING_DLIB) {
            if (-not $env:BAY_SIGNING_METADATA) { throw 'BAY_SIGNING_METADATA is required with BAY_SIGNING_DLIB' }
            $signArgs += @('/dlib', $env:BAY_SIGNING_DLIB, '/dmdf', $env:BAY_SIGNING_METADATA)
        } else { $signArgs += @('/sha1', $env:BAY_SIGNING_CERT_SHA1) }
        # Discover the publisher from an actual signature, including Azure's
        # short-lived signing certificate, before embedding the trusted policy.
        & $signtool sign @signArgs (Join-Path $stage 'Bay.exe')
        if ($LASTEXITCODE -ne 0) { throw 'Could not determine the signing publisher' }
    }
    # @() around the whole statement: an if returns its array unrolled (none becomes $null,
    # one a string), and the update policy needs a JSON array either way.
    $publisher = @(if (-not $Unsigned) { (Get-AuthenticodeSignature (Join-Path $stage 'Bay.exe')).SignerCertificate.Thumbprint })
    $publisherSubject = if ($Unsigned) { '' } else { (Get-AuthenticodeSignature (Join-Path $stage 'Bay.exe')).SignerCertificate.Subject }
    $origins = @(@($FeedUrl, $DownloadBaseUrl) | Where-Object { $_ } | ForEach-Object {
        ([uri]$_).GetLeftPart([UriPartial]::Authority).TrimEnd('/').ToLowerInvariant()
    } | Select-Object -Unique)
    $parts = $Version.Split('.')
    $buildNumber = if ($parts.Count -eq 4) { $parts[3] } else { '0' }
    $policy = @{ enabled = (-not $Unsigned -and [bool]$FeedUrl -and [bool]$DownloadBaseUrl);
        version = $Version; appVersion = $Version; buildNumber = $buildNumber; channel = $Channel;
        feedUrl = $FeedUrl; publisherThumbprints = $publisher; allowedOrigins = $origins;
        publisherSubject = $publisherSubject; allowPublisherRenewal = [bool]$env:BAY_SIGNING_DLIB;
        scriptSha256 = (Get-FileHash (Join-Path $stage 'update.ps1') -Algorithm SHA256).Hash.ToLowerInvariant() }
    $policyPath = Join-Path $stage 'update-config.json'
    $policy | ConvertTo-Json -Depth 6 | Set-Content $policyPath -Encoding utf8
    & python (Join-Path $PSScriptRoot 'embed-update-config.py') --executable (Join-Path $stage 'Bay.exe') --config $policyPath
    if ($LASTEXITCODE -ne 0) { throw 'Embedding the signed update policy failed' }
    if (-not $Unsigned) {
        # Resource editing invalidates the preliminary signature. Sign every PE
        # afterwards, with one publisher for Chrome's executable/chrome_elf checks.
        foreach ($file in Get-ChildItem $stage -Recurse -File | Where-Object { $_.Extension -in '.exe', '.dll' }) {
            & $signtool sign @signArgs $file.FullName
            if ($LASTEXITCODE -ne 0) { throw "Signing failed: $($file.FullName)" }
            $signature = Get-AuthenticodeSignature $file.FullName
            if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -notin $publisher) {
                throw "The signing publisher changed while packaging: $($file.FullName)"
            }
        }
    }
    if ($Msix) {
        & python (Join-Path $PSScriptRoot 'msix.py') --stage $stage --version $Version
        if ($LASTEXITCODE -ne 0) { throw 'Writing the MSIX manifest failed' }
        # resources.pri lets Windows pick each logo's scale and target size. Its config stays out of the package.
        $priConfig = Join-Path ([IO.Path]::GetTempPath()) ('Bay-priconfig-' + [guid]::NewGuid() + '.xml')
        try {
            & $makepri createconfig /cf $priConfig /dq en-US /pv 10.0.0 /o
            if ($LASTEXITCODE -ne 0) { throw 'makepri createconfig failed' }
            & $makepri new /pr $stage /cf $priConfig /mn (Join-Path $stage 'AppxManifest.xml') /of (Join-Path $stage 'resources.pri') /o
            if ($LASTEXITCODE -ne 0) { throw 'makepri new failed' }
        } finally { Remove-Item $priConfig -Force -ErrorAction SilentlyContinue }
        $package = Join-Path $OutputDirectory "Bay-$Version-windows-x64.msix"
        & $makeappx pack /d $stage /p $package /o
        if ($LASTEXITCODE -ne 0) { throw 'makeappx pack failed' }
        $checksum = (Get-FileHash $package -Algorithm SHA256).Hash.ToLowerInvariant()
        "$checksum  $([IO.Path]::GetFileName($package))" | Set-Content "$package.sha256" -Encoding ascii
        Write-Output $package
        return
    }
    # Inno signs its generated uninstaller at compile time, then the setup binary.
    $arguments = @("/DAppVersion=$Version", "/DStageDir=$stage", "/DOutputDir=$OutputDirectory")
    if (-not $Unsigned) {
        $command = '"' + $signtool + '" sign ' + (($signArgs | ForEach-Object { '"' + $_ + '"' }) -join ' ') + ' $f'
        $arguments += '/DSignToolCommand=1', "/Sbay=$command"
    }
    & $compilerPath @arguments (Join-Path $repo 'packaging/windows/Bay.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }
    $installer = Join-Path $OutputDirectory "Bay-$Version-windows-x64-setup.exe"
    if (-not (Test-Path $installer)) { throw 'Installer was not produced' }
    if (-not $Unsigned -and (Get-AuthenticodeSignature $installer).Status -ne 'Valid') { throw 'Installer signature validation failed' }
    $checksum = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLowerInvariant()
    "$checksum  $([IO.Path]::GetFileName($installer))" | Set-Content "$installer.sha256" -Encoding ascii
    $notes = Join-Path $repo "release-notes/windows/$Version.md"
    $releaseNotes = if (Test-Path $notes) { Get-Content $notes -Raw } else { '' }
    @{ version = $Version; channel = $Channel; sha256 = $checksum; signed = -not $Unsigned;
       url = if ($DownloadBaseUrl) { $DownloadBaseUrl.TrimEnd('/') + '/' + [IO.Path]::GetFileName($installer) } else { $null };
       releaseNotes = $releaseNotes } | ConvertTo-Json | Set-Content (Join-Path $OutputDirectory "$Channel.json") -Encoding utf8
    $pdbs = @(Get-ChildItem $AppDirectory -Recurse -Filter '*.pdb' -File)
    if ($pdbs.Count) { Compress-Archive -Path $pdbs.FullName -DestinationPath (Join-Path $OutputDirectory "Bay-$Version-windows-x64-symbols.zip") -Force }
    Write-Output $installer
} finally { Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue }
