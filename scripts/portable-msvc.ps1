<#
.SYNOPSIS
  OnlyDOMs Portable MSVC Linker Bootstrapper (Windows, zero Visual Studio installer)
.DESCRIPTION
  Downloads minimal MSVC linker tools (link.exe, lib.exe, CRT libs) and Windows SDK
  import libraries from the official Visual Studio 2022 release manifest into
  %LOCALAPPDATA%\OnlyDOMs\portable-msvc without requiring Visual Studio IDE,
  administrative privileges, or Python.
#>
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "OnlyDOMs\portable-msvc"),
    [ValidateSet("x64", "arm64")]
    [string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "x64" }),
    [switch]$Force
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$envJsonPath = Join-Path $InstallDir "env.json"
if (-not $Force -and (Test-Path $envJsonPath)) {
    try {
        $existing = Get-Content $envJsonPath -Raw | ConvertFrom-Json
        if ($existing.link_exe -and (Test-Path $existing.link_exe)) {
            Write-Host "[+] Portable MSVC already installed at $InstallDir"
            exit 0
        }
    } catch {}
}

Write-Host "[*] Initializing Portable MSVC ($Arch) into $InstallDir..."
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$tmpDir = Join-Path $InstallDir "_tmp"
New-Item -ItemType Directory -Force -Path $tmpDir | Out-Null

function Get-Json($Url) {
    $resp = Invoke-WebRequest -Uri $Url -UseBasicParsing
    return ($resp.Content | ConvertFrom-Json)
}

function Download-File($Url, $Dest) {
    if (Test-Path $Dest) { return }
    Invoke-WebRequest -Uri $Url -OutFile $Dest -UseBasicParsing
}

Write-Host "[*] Fetching Visual Studio release channel manifest..."
$channel = Get-Json "https://aka.ms/vs/17/release/channel"
$vsManifestItem = $channel.channelItems | Where-Object { $_.id -eq "Microsoft.VisualStudio.Manifests.VisualStudio" } | Select-Object -First 1
if (-not $vsManifestItem) {
    throw "Could not locate Visual Studio manifest in channel."
}
$manifestUrl = $vsManifestItem.payloads[0].url
Write-Host "[*] Downloading package manifest..."
$manifest = Get-Json $manifestUrl

$packagesById = @{}
foreach ($p in $manifest.packages) {
    if (-not $packagesById.ContainsKey($p.id)) {
        $packagesById[$p.id] = [System.Collections.Generic.List[object]]::new()
    }
    $packagesById[$p.id].Add($p)
}

function Get-LatestPackage($IdPattern) {
    $matches = $manifest.packages | Where-Object { $_.id -match $IdPattern }
    if (-not $matches) { return $null }
    return ($matches | Sort-Object { $_.version } -Descending | Select-Object -First 1)
}

# Resolve latest MSVC toolset version from Microsoft.VC.<ver>.Tools.HostX64.TargetX64.base
$hostTag = "HostX64"
$targetTag = if ($Arch -eq "arm64") { "TargetARM64" } else { "TargetX64" }
$msvcToolsPkg = Get-LatestPackage "^Microsoft\.VC\.[\d\.]+\.Tools\.$hostTag\.$targetTag\.base$"
if (-not $msvcToolsPkg) {
    throw "Failed to locate MSVC Tools package for $hostTag.$targetTag in VS manifest."
}
if ($msvcToolsPkg.id -match "^Microsoft\.VC\.([\d\.]+)\.Tools\.") {
    $msvcVer = $Matches[1]
} else {
    throw "Could not parse MSVC version from $($msvcToolsPkg.id)"
}
Write-Host "[*] Selected MSVC toolset $msvcVer ($Arch)"

$vcPackages = @(
    "Microsoft.VC.$msvcVer.Tools.$hostTag.$targetTag.base",
    "Microsoft.VC.$msvcVer.Tools.$hostTag.$targetTag.Res.base",
    "Microsoft.VC.$msvcVer.CRT.Headers.base",
    "Microsoft.VC.$msvcVer.CRT.$Arch.Desktop.base",
    "Microsoft.VC.$msvcVer.CRT.$Arch.Store.base"
)

foreach ($pkgId in $vcPackages) {
    $pkgList = $packagesById[$pkgId]
    if (-not $pkgList) { continue }
    $pkg = $pkgList | Where-Object { -not $_.language -or $_.language -eq "en-US" } | Select-Object -First 1
    if (-not $pkg) { $pkg = $pkgList[0] }
    foreach ($payload in $pkg.payloads) {
        $zipPath = Join-Path $tmpDir ($payload.fileName -replace '\.vsix$', '.zip')
        Write-Host "    Downloading $($payload.fileName)..."
        Download-File $payload.url $zipPath
        Expand-Archive -Path $zipPath -DestinationPath $tmpDir -Force
    }
}

$contentsDir = Join-Path $tmpDir "Contents"
if (Test-Path $contentsDir) {
    Copy-Item -Path (Join-Path $contentsDir "*") -Destination $InstallDir -Recurse -Force
}

# Locate minimal Windows SDK MSI packages (UCRT + Desktop Headers/Libs)
$sdkPkg = Get-LatestPackage "^Win11SDK_10\.0\.\d+$"
if (-not $sdkPkg) {
    $sdkPkg = Get-LatestPackage "^Win10SDK_10\.0\.\d+$"
}
if (-not $sdkPkg) {
    throw "Failed to locate Windows SDK package in VS manifest."
}
Write-Host "[*] Selected Windows SDK $($sdkPkg.id)"

$sdkDownloadDir = Join-Path $tmpDir "sdk"
New-Item -ItemType Directory -Force -Path $sdkDownloadDir | Out-Null

$targetMsis = @(
    "Universal CRT Headers Libraries and Sources-x86_en-us.msi",
    "Windows SDK Desktop Libs $Arch-x86_en-us.msi",
    "Windows SDK Desktop Headers $Arch-x86_en-us.msi",
    "Windows SDK for Windows Store Apps Libs-x86_en-us.msi",
    "Windows SDK for Windows Store Apps Headers-x86_en-us.msi"
)

# Also download any .cab referenced by those MSIs
$neededPayloads = @()
foreach ($payload in $sdkPkg.payloads) {
    $name = [System.IO.Path]::GetFileName($payload.fileName)
    if ($targetMsis -contains $name) {
        $neededPayloads += $payload
    }
}

foreach ($payload in $neededPayloads) {
    $dest = Join-Path $sdkDownloadDir ([System.IO.Path]::GetFileName($payload.fileName))
    Write-Host "    Downloading $([System.IO.Path]::GetFileName($payload.fileName))..."
    Download-File $payload.url $dest
}

# Download CAB payloads referenced by selected MSIs using Windows Installer COM or fallback all small cabs
$msiFiles = Get-ChildItem -Path $sdkDownloadDir -Filter "*.msi"
$installer = New-Object -ComObject WindowsInstaller.Installer
$neededCabs = New-Object System.Collections.Generic.HashSet[string]
foreach ($msi in $msiFiles) {
    try {
        $db = $installer.GetType().InvokeMember("OpenDatabase", "InvokeMethod", $null, $installer, @($msi.FullName, 0))
        $view = $db.GetType().InvokeMember("OpenView", "InvokeMethod", $null, $db, @("SELECT Cabinet FROM Media"))
        $view.GetType().InvokeMember("Execute", "InvokeMethod", $null, $view, $null)
        while ($true) {
            $rec = $view.GetType().InvokeMember("Fetch", "InvokeMethod", $null, $view, $null)
            if (-not $rec) { break }
            $cab = $rec.GetType().InvokeMember("StringData", "GetProperty", $null, $rec, @(1))
            if ($cab) {
                $cabClean = $cab.TrimStart('#')
                [void]$neededCabs.Add($cabClean)
            }
        }
    } catch {}
}

foreach ($payload in $sdkPkg.payloads) {
    $name = [System.IO.Path]::GetFileName($payload.fileName)
    if ($neededCabs.Contains($name)) {
        $dest = Join-Path $sdkDownloadDir $name
        Write-Host "    Downloading $name..."
        Download-File $payload.url $dest
    }
}

$sdkExtractRoot = Join-Path $InstallDir "Windows Kits\10"
New-Item -ItemType Directory -Force -Path $sdkExtractRoot | Out-Null
foreach ($msi in $msiFiles) {
    Write-Host "    Extracting $($msi.Name)..."
    $p = Start-Process -FilePath "msiexec.exe" -ArgumentList "/a `"$($msi.FullName)`" /quiet TARGETDIR=`"$InstallDir`"" -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        Write-Warning "msiexec exited with $($p.ExitCode) for $($msi.Name)"
    }
}

# Clean up temp downloads
Remove-Item -Path $tmpDir -Recurse -Force -ErrorAction SilentlyContinue

# Resolve paths for link.exe, LIB, and INCLUDE
$msvcBin = Get-ChildItem -Path (Join-Path $InstallDir "VC\Tools\MSVC") -Filter "link.exe" -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match "Hostx64\\$Arch" } | Select-Object -First 1
if (-not $msvcBin) {
    throw "link.exe not found after Portable MSVC extraction."
}
$msvcToolBinDir = $msvcBin.DirectoryName
$msvcVerDir = (Get-Item $msvcToolBinDir).Parent.Parent.Parent.FullName
$msvcLibDir = Join-Path $msvcVerDir "lib\$Arch"
$msvcIncDir = Join-Path $msvcVerDir "include"

$sdkLibRoot = Join-Path $InstallDir "Windows Kits\10\Lib"
$sdkVerDir = Get-ChildItem -Path $sdkLibRoot -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1
if (-not $sdkVerDir) {
    throw "Windows SDK Lib directory not found after extraction."
}
$ucrtLib = Join-Path $sdkVerDir.FullName "ucrt\$Arch"
$umLib = Join-Path $sdkVerDir.FullName "um\$Arch"

$sdkIncRoot = Join-Path $InstallDir "Windows Kits\10\Include"
$sdkIncVer = Get-ChildItem -Path $sdkIncRoot -Directory -ErrorAction SilentlyContinue | Sort-Object Name -Descending | Select-Object -First 1

$libEnv = (@($msvcLibDir, $ucrtLib, $umLib) | Where-Object { Test-Path $_ }) -join ";"
$incEnv = @()
if (Test-Path $msvcIncDir) { $incEnv += $msvcIncDir }
if ($sdkIncVer) {
    foreach ($sub in @("ucrt", "um", "shared")) {
        $d = Join-Path $sdkIncVer.FullName $sub
        if (Test-Path $d) { $incEnv += $d }
    }
}
$incStr = $incEnv -join ";"

$envObj = [ordered]@{
    arch         = $Arch
    link_exe     = $msvcBin.FullName
    path_prepend = $msvcToolBinDir
    LIB          = $libEnv
    INCLUDE      = $incStr
}
$envObj | ConvertTo-Json -Depth 4 | Set-Content -Path $envJsonPath -Encoding UTF8

$batLines = @(
    "@echo off",
    "set `"PATH=$msvcToolBinDir;%PATH%`"",
    "set `"LIB=$libEnv;%LIB%`"",
    "set `"INCLUDE=$incStr;%INCLUDE%`""
)
$batLines | Set-Content -Path (Join-Path $InstallDir "setup_env.bat") -Encoding ASCII

Write-Host "[+] Portable MSVC ready: $($msvcBin.FullName)"
