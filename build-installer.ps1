param([switch]$SkipPublish, [string]$NsisPath, [switch]$TestPackage)
$ErrorActionPreference = 'Stop'
$projectRoot = $PSScriptRoot
$product = 'HEVCPlayer'
$appName = 'HEVC 플레이어'
if (-not $SkipPublish) { & (Join-Path $projectRoot 'build.ps1') }
$manifest = Get-Content -LiteralPath (Join-Path $projectRoot 'Cargo.toml') -Raw
$match = [regex]::Match($manifest, '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)(?:-beta\.([1-9]\d*))?"')
if (!$match.Success) { throw 'Expected a release or beta version in Cargo.toml' }
$version = [version]$match.Groups[1].Value
$beta = [int]$match.Groups[2].Value
$appVersion = if ($beta) { "$($version.ToString(3))b$beta" } elseif ($version.Build -eq 0) { $version.ToString(2) } else { $version.ToString(3) }
$appId = $product
$payloadRoot = Join-Path $projectRoot "target\publish\$product"
$playerExe = Join-Path $payloadRoot "$product.exe"
$fileVersion = "$($version.ToString(3)).$beta"
$playerInfo = (Get-Item -LiteralPath $playerExe).VersionInfo
if ($playerInfo.ProductVersion -ne $appVersion -or [version]$playerInfo.FileVersion -ne [version]$fileVersion) { throw 'Published player version differs from the project. Publish again.' }
if (-not (Test-Path -LiteralPath (Join-Path $payloadRoot 'libvlc\win-x64\plugins\plugins.dat'))) { throw 'Published decoder index is missing.' }

if (-not $NsisPath) {
    $nsisRoot = Join-Path $projectRoot '.tools\nsis\nsis-3.13'
    $NsisPath = Join-Path $nsisRoot 'Bin\makensis.exe'
    if (-not (Test-Path -LiteralPath $NsisPath)) {
        $archive = Join-Path $projectRoot '.tools\nsis-3.13.zip'
        $url = 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip'
        try {
            Invoke-WebRequest -Uri $url -OutFile $archive
        } catch {
            # Some SourceForge redirects go to an interactive challenge page.
            # Use the same archive from a mirror, with the same pinned digest.
            Invoke-WebRequest -Uri ($url.Replace('downloads.sourceforge.net','phoenixnap.dl.sourceforge.net')) -OutFile $archive
        }
        $bytes = [IO.File]::ReadAllBytes($archive)
        if ($bytes[0] -ne 0x50 -or $bytes[1] -ne 0x4b) {
            $html = [Text.Encoding]::UTF8.GetString($bytes)
            $match = [regex]::Match($html, 'data-release-url="([^"]+)"')
            if (-not $match.Success) { throw 'NSIS download page did not supply a file URL.' }
            Invoke-WebRequest -Uri ([Net.WebUtility]::HtmlDecode($match.Groups[1].Value)) -OutFile $archive
        }
        # SHA-256 published by the NSIS project on its SourceForge download page.
        $expected = 'BA63DFFC4410EE89193E1CB5A41989991BD77C61068DA17E3156D136B7B0B3D8'
        if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expected) { throw 'NSIS compiler archive checksum mismatch.' }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($archive, (Join-Path $projectRoot '.tools\nsis'), $true)
    }
    $env:NSISDIR = $nsisRoot
}

$buildRoot = Join-Path $projectRoot "target\installer-build\$appId"
New-Item -ItemType Directory -Path $buildRoot -Force | Out-Null
$payloadInclude = Join-Path $buildRoot 'Payload.nsh'
$payloadFiles = @(Get-ChildItem -LiteralPath $payloadRoot -Recurse -File | Sort-Object FullName)
function ConvertTo-NsisLiteral([string]$value) { $value.Replace('$', '$$').Replace('"', '$\"') }
$lines = [Collections.Generic.List[string]]::new()
$lines.Add('# -*- coding: utf-8 -*-')
$extensions = @(Get-Content -LiteralPath (Join-Path $projectRoot 'media-formats.json') -Raw | ConvertFrom-Json)
if (@($extensions | Where-Object { $_ -notmatch '^\.[a-z0-9]+$' }).Count -gt 0 -or @($extensions | Select-Object -Unique).Count -ne $extensions.Count) {
    throw 'Invalid or duplicate media extensions in media-formats.json.'
}
$lines.Add('!macro ForEachVideoExtension ACTION')
foreach ($extension in $extensions) { $lines.Add('    !insertmacro ${ACTION} "' + $extension + '"') }
$lines.Add('!macroend')
$lines.Add('!macro InstallPayload')
$lastDirectory = $null
foreach ($file in $payloadFiles) {
    $relative = [IO.Path]::GetRelativePath($payloadRoot, $file.FullName)
    $directory = [IO.Path]::GetDirectoryName($relative)
    if ($directory -ne $lastDirectory) {
        $suffix = if ($directory) { '\' + (ConvertTo-NsisLiteral $directory) } else { '' }
        $lines.Add('    SetOutPath "$INSTDIR' + $suffix + '"')
        $lastDirectory = $directory
    }
    $lines.Add('    File "' + (ConvertTo-NsisLiteral $file.FullName) + '"')
}
$lines.Add('!macroend')
$lines.Add('!macro RemovePayload')
foreach ($file in $payloadFiles) {
    $relative = [IO.Path]::GetRelativePath($payloadRoot, $file.FullName)
    $lines.Add('    Delete "$INSTDIR\' + (ConvertTo-NsisLiteral $relative) + '"')
}
$directories = Get-ChildItem -LiteralPath $payloadRoot -Recurse -Directory | Sort-Object { $_.FullName.Length } -Descending
foreach ($directory in $directories) {
    $relative = [IO.Path]::GetRelativePath($payloadRoot, $directory.FullName)
    $lines.Add('    RMDir "$INSTDIR\' + (ConvertTo-NsisLiteral $relative) + '"')
}
$lines.Add('!macroend')
[IO.File]::WriteAllLines($payloadInclude, $lines, [Text.UTF8Encoding]::new($true))
$output = Join-Path $projectRoot "artifacts\$product-Setup-$appVersion-x64.exe"
if ($TestPackage) {
    $output = Join-Path $projectRoot "test-results\$product-InstallerTest.exe"
    $appName += ' 설치 검사'
    $appId += '.InstallerTest'
}
New-Item -ItemType Directory -Path ([IO.Path]::GetDirectoryName($output)) -Force | Out-Null
$registeredApp = [Uri]::EscapeDataString($appName)
$sizeKB = [int][Math]::Ceiling(($payloadFiles | Measure-Object Length -Sum).Sum / 1KB)
$arguments = @('/V3', '/WX', '/NOCD', '/INPUTCHARSET', 'UTF8', "/DAPP_ID=$appId", "/DAPP_NAME=$appName", "/DAPP_VERSION=$appVersion", "/DFILE_VERSION=$fileVersion",
    "/DAPP_EXE=$product.exe", "/DOUTPUT_FILE=$output", "/DPAYLOAD_INCLUDE=$payloadInclude", "/DINSTALL_SIZE_KB=$sizeKB",
    ('/DAPP_ICON=' + (Join-Path $projectRoot 'assets\HEVCPlayer.ico')),
    "/DDEFAULT_APPS_URI=ms-settings:defaultapps?registeredAppUser=$registeredApp",
    (Join-Path $projectRoot 'installer\HEVCPlayer.nsi'))
if ($TestPackage) {
    $arguments = @('/DPREVIOUS_ID=HEVCPlayerRust.InstallerTest', '/DPREVIOUS_NAME=HEVC 플레이어 (Rust) 설치 검사') + $arguments
}
& $NsisPath @arguments
if ($LASTEXITCODE -ne 0) { throw "Installer compilation failed: $LASTEXITCODE" }
$hash = Get-FileHash -LiteralPath $output -Algorithm SHA256
($hash.Hash.ToLowerInvariant() + '  ' + [IO.Path]::GetFileName($output)) | Set-Content -LiteralPath ([IO.Path]::ChangeExtension($output, '.sha256.txt'))
Get-Item -LiteralPath $output | Select-Object FullName, Length
