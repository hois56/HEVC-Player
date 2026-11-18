$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$target = Join-Path $projectRoot 'runtime\ffmpeg'
$expected = '60F467265B1E312373DBCD92200C2618A74850F98D3D078E94296BB3FA2047BA'
if ((Test-Path -LiteralPath (Join-Path $target 'ffmpeg.exe')) -and
    (Test-Path -LiteralPath (Join-Path $target 'ffprobe.exe'))) { return }
$downloads = Join-Path $projectRoot '.tools\ffmpeg-download'
New-Item -ItemType Directory -Path $downloads -Force | Out-Null
$archive = Join-Path $downloads 'ffmpeg-9.0.2.zip'
if (-not (Test-Path -LiteralPath $archive)) {
    Invoke-WebRequest -Uri 'https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.0.2-essentials_build.zip' -OutFile $archive
}
if ((Get-FileHash -LiteralPath $archive).Hash -ne $expected) { throw 'FFmpeg archive checksum mismatch.' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
New-Item -ItemType Directory -Path $target -Force | Out-Null
$zip = [IO.Compression.ZipFile]::OpenRead($archive)
try {
    foreach ($name in @('ffmpeg.exe','ffprobe.exe')) {
        $entry = $zip.Entries | Where-Object { $_.FullName.EndsWith('/bin/' + $name) } | Select-Object -First 1
        if (-not $entry) { throw "Missing FFmpeg tool: $name" }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $target $name), $true)
    }
} finally { $zip.Dispose() }
