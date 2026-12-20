param([string]$InstallerPath, [switch]$Isolated)
$ErrorActionPreference = 'Stop'
$projectRoot = $PSScriptRoot
$appName = 'HEVC 플레이어'
$product = 'HEVCPlayer'
$appId = $product
$source = Join-Path $projectRoot "target\publish\$product"
if ($Isolated) {
    & (Join-Path $projectRoot 'build-installer.ps1') -TestPackage
    $InstallerPath = Join-Path $projectRoot "test-results\$product-InstallerTest.exe"
    $appName += ' 설치 검사'
    $appId += '.InstallerTest'
}
$appKey = 'HKCU:\Software\' + $appId
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\' + $appId
$registeredApps = 'HKCU:\Software\RegisteredApplications'
$startMenu = Join-Path ([Environment]::GetFolderPath('Programs')) $appName
function Read-RegistryValue([string]$path, [string]$name) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($path.Substring('HKCU:\'.Length))
    if ($null -eq $key) { return $null }
    try { return $key.GetValue($name) } finally { $key.Dispose() }
}
function Get-ExistingPlayerRegistration {
    @(
        (Read-RegistryValue 'HKCU:\Software\HEVCPlayer' 'InstallLocation'),
        (Read-RegistryValue 'HKCU:\Software\RegisteredApplications' 'HEVC 플레이어'),
        (Read-RegistryValue 'HKCU:\Software\Classes\HEVCPlayer.Video\shell\open\command' ''),
        (Read-RegistryValue 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\HEVCPlayer' 'DisplayVersion')
    ) | ConvertTo-Json -Compress
}
$existingRegistration = if ($Isolated) { Get-ExistingPlayerRegistration } else { $null }
$ownedKeys = @($appKey, $uninstallKey, "HKCU:\Software\Classes\$appId.Video", "HKCU:\Software\Classes\Applications\$appId.exe")
foreach ($key in $ownedKeys) { if (Test-Path -LiteralPath $key) { throw "Existing HEVC player registration found; leave the current installation untouched: $key" } }
if ((Read-RegistryValue $registeredApps $appName) -or (Test-Path -LiteralPath $startMenu)) {
    throw 'Existing HEVC player registration or Start menu folder found; do not overwrite it during tests.'
}
if (-not $InstallerPath) {
    $InstallerPath = (Get-ChildItem -LiteralPath (Join-Path $projectRoot 'artifacts') -Filter "$product-Setup-*-x64.exe" -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}
if (-not $InstallerPath) { throw 'Build the installer first.' }
$InstallerPath = (Resolve-Path -LiteralPath $InstallerPath).Path
$testRoot = Join-Path $projectRoot ('test-results\installer-' + [Guid]::NewGuid().ToString('N'))
$installDirectory = Join-Path $testRoot '한글 설치 경로'
New-Item -ItemType Directory -Path $installDirectory -Force | Out-Null
if (-not (Test-Path -LiteralPath (Join-Path $source "$product.exe"))) {
    $releaseVersion = (Get-Item -LiteralPath $InstallerPath).VersionInfo.ProductVersion
    $archive = Join-Path (Split-Path $InstallerPath) "$product-$releaseVersion-x64.zip"
    $reference = Join-Path $testRoot 'reference'
    [IO.Compression.ZipFile]::ExtractToDirectory($archive, $reference)
    $source = Join-Path $reference $product
}
$sentinel = Join-Path $installDirectory '보존할 사용자 파일.txt'
[IO.File]::WriteAllText($sentinel, 'This file is not owned by the installer.')
$extensions = @(Get-Content -LiteralPath (Join-Path $projectRoot 'media-formats.json') -Raw | ConvertFrom-Json)
function Get-DefaultSnapshot {
    $result = @{}
    foreach ($extension in $extensions) {
        $key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\$extension\UserChoice"
        $result[$extension] = Read-RegistryValue $key 'ProgId'
    }
    return $result
}
function Assert-Check([bool]$condition, [string]$description) {
    if (-not $condition) { throw "FAIL: $description" }
    Write-Output "PASS: $description"
}
$before = Get-DefaultSnapshot
$installed = $false
try {
    $process = Start-Process -FilePath $InstallerPath -ArgumentList "/S /D=$installDirectory" -WindowStyle Hidden -PassThru
    $installed = $true
    if (-not $process.WaitForExit(30000)) { throw 'Silent installation did not complete in 30 seconds.' }
    Assert-Check ($process.ExitCode -eq 0) 'Installer completes successfully in a Unicode path'
    $payload = @(Get-ChildItem -LiteralPath $source -Recurse -File)
    foreach ($file in $payload) {
        $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
        $target = Join-Path $installDirectory $relative
        if (-not (Test-Path -LiteralPath $target)) { throw "Missing installed file: $relative" }
        if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne (Get-FileHash -LiteralPath $target).Hash) { throw "Installed file mismatch: $relative" }
    }
    Assert-Check ($payload.Count -gt 0) "All $($payload.Count) installed files match the published player"
    Assert-Check ((Read-RegistryValue $registeredApps $appName) -eq "Software\$appId\Capabilities") 'Player appears in the Windows default-app registry'
    foreach ($extension in $extensions) {
        Assert-Check ((Read-RegistryValue ($appKey + '\Capabilities\FileAssociations') $extension) -eq "$appId.Video") "$extension can be assigned to the player"
    }
    $openCommand = Read-RegistryValue "HKCU:\Software\Classes\$appId.Video\shell\open\command" ''
    $exe = Join-Path $installDirectory "$product.exe"
    Assert-Check ($openCommand -eq ('"' + $exe + '" "%1"')) 'File-open command quotes both the app and video paths'
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $startMenu ($appName + '.lnk')))
    Assert-Check ($shortcut.TargetPath -eq $exe) 'Start menu shortcut launches the installed player'
    $settingsShortcut = $shell.CreateShortcut((Join-Path $startMenu '기본 동영상 앱 설정.lnk'))
    $expectedUri = 'ms-settings:defaultapps?registeredAppUser=' + [Uri]::EscapeDataString($appName)
    $settingsUri = if ([Environment]::OSVersion.Version.Build -ge 22000) { $expectedUri } else { 'ms-settings:defaultapps' }
    Assert-Check ($settingsShortcut.Arguments -eq $settingsUri) 'Default-app settings link uses the registered player name'
    $expectedVersion = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
    Assert-Check ((Read-RegistryValue $uninstallKey 'DisplayVersion') -eq $expectedVersion) 'Windows installed-app entry has the correct version'
    if ($Isolated) {
        # Only the isolated test identity is changed. The application must
        # stay untouched until the last instance releases its executable.
        $same = Start-Process -FilePath $InstallerPath -ArgumentList '/S /UPDATE' -WindowStyle Hidden -PassThru -Wait
        Assert-Check ($same.ExitCode -eq 3) 'Auto-update skips the installed version'
        if ($expectedVersion -match '^(.+)b\d+$') {
            Set-ItemProperty -LiteralPath $uninstallKey -Name DisplayVersion -Value $Matches[1]
            $beta = Start-Process -FilePath $InstallerPath -ArgumentList '/S /UPDATE' -WindowStyle Hidden -PassThru -Wait
            Assert-Check ($beta.ExitCode -eq 3) 'A beta cannot replace the final release with the same base version'
        }
        Set-ItemProperty -LiteralPath $uninstallKey -Name DisplayVersion -Value '999.0'
        $older = Start-Process -FilePath $InstallerPath -ArgumentList '/S /UPDATE' -WindowStyle Hidden -PassThru -Wait
        Assert-Check ($older.ExitCode -eq 3) 'Auto-update cannot downgrade the player'
        Set-ItemProperty -LiteralPath $uninstallKey -Name DisplayVersion -Value '0.1'
        $held = [IO.File]::OpenRead($exe)
        try {
            $upgrade = Start-Process -FilePath $InstallerPath -ArgumentList '/S /UPDATE' -WindowStyle Hidden -PassThru
            Assert-Check (!$upgrade.WaitForExit(1200)) 'Update waits while the installed executable is in use'
        } finally { $held.Dispose() }
        Assert-Check ($upgrade.WaitForExit(30000) -and $upgrade.ExitCode -eq 0) 'Silent auto-update completes after release'
        Assert-Check ((Read-RegistryValue $uninstallKey 'DisplayVersion') -eq $expectedVersion -and
            (Read-RegistryValue $appKey 'InstallLocation') -eq $installDirectory -and
            (Read-RegistryValue "HKCU:\Software\Classes\$appId.Video\shell\open\command" '') -eq $openCommand -and
            ($shell.CreateShortcut((Join-Path $startMenu ($appName + '.lnk')))).TargetPath -eq $exe -and
            (Get-FileHash $exe).Hash -eq (Get-FileHash (Join-Path $source "$product.exe")).Hash) 'Auto-update preserves the install path, shortcut and file association'
    }
    $after = Get-DefaultSnapshot
    Assert-Check (@($extensions | Where-Object { $before[$_] -ne $after[$_] }).Count -eq 0) 'Installation preserves the current default video applications'

    . (Join-Path $projectRoot 'tools\player-window-probe.ps1')
    $sample = Join-Path $projectRoot '.tools\samples\HEVC_4K.mkv'
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.UseShellExecute = $false
    $start.Environment['LOCALAPPDATA'] = Join-Path $testRoot 'profile'
    $start.ArgumentList.Add($sample)
    $player = [Diagnostics.Process]::Start($start)
    try {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        do {
            $player.Refresh()
            $window = [PlayerWindowProbe]::Find($player.Id)
            $ready = $window -ne [IntPtr]::Zero -and [PlayerWindowProbe]::HasVideoSurface($window)
            if (!$ready) { Start-Sleep -Milliseconds 60 }
        } while (!$ready -and !$player.HasExited -and $watch.Elapsed.TotalSeconds -lt 15)
        Assert-Check $ready 'Installed player opens the HEVC sample with its bundled decoder'
        $help = [PlayerWindowProbe]::ReadHelp($window,$false)
        Assert-Check (($help -split '\r?\n')[0] -eq "현재 버전  V$expectedVersion" -and $help.Contains('Ctrl+S')) 'Help button shows the installed version above the shortcuts'
        Assert-Check ([PlayerWindowProbe]::ReadHelp($window,$true) -eq $help) 'F1 shows the same help and version'
        Assert-Check ([PlayerWindowProbe]::PostMessage($window, 0x10, 0, 0)) 'Close request delivered to the player window'
        Assert-Check ($player.WaitForExit(8000)) 'Installed player exits after closing'
        Assert-Check ($player.ExitCode -eq 0) "Installed player closes cleanly (exit $($player.ExitCode))"
    } finally {
        if (!$player.HasExited) { $player.Kill(); $player.WaitForExit() }
        $player.Dispose()
    }
} finally {
    $uninstaller = Join-Path $installDirectory 'Uninstall.exe'
    if ($installed -and (Test-Path -LiteralPath $uninstaller)) {
        $process = Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -PassThru
        $null = $process.WaitForExit(30000)
        # NSIS runs its uninstaller from a temporary copy so it can remove itself.
        $watch = [Diagnostics.Stopwatch]::StartNew()
        while (((Test-Path -LiteralPath $uninstallKey) -or (Test-Path -LiteralPath $uninstaller)) -and $watch.ElapsedMilliseconds -lt 15000) {
            Start-Sleep -Milliseconds 100
        }
    }
}
foreach ($key in $ownedKeys) { Assert-Check (-not (Test-Path -LiteralPath $key)) "Uninstaller removes its own registration: $key" }
Assert-Check (-not (Test-Path -LiteralPath $startMenu)) 'Uninstaller removes its own Start menu shortcuts'
Assert-Check (-not (Test-Path -LiteralPath (Join-Path $installDirectory "$product.exe"))) 'Uninstaller removes the installed player'
Assert-Check (Test-Path -LiteralPath $sentinel) 'Uninstaller preserves unrelated files in a custom installation folder'
$after = Get-DefaultSnapshot
Assert-Check (@($extensions | Where-Object { $before[$_] -ne $after[$_] }).Count -eq 0) 'Uninstallation preserves the current default video applications'
if ($Isolated) { Assert-Check ((Get-ExistingPlayerRegistration) -eq $existingRegistration) 'Verification preserves the existing player installation registration' }
Write-Output 'Installer verification completed.'
