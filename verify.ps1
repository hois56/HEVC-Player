$ErrorActionPreference = 'Stop'
$projectRoot = $PSScriptRoot
$sampleDirectory = Join-Path $projectRoot '.tools\samples'
New-Item -ItemType Directory -Force -Path $sampleDirectory | Out-Null
$samples = @(
    @{ Name = 'HEVC_Main8.hevc'; Url = 'https://fate-suite.ffmpeg.org/hevc-conformance/AMP_A_Samsung_6.bit' },
    @{ Name = '한글 영상 10bit.mov'; Url = 'https://fate-suite.ffmpeg.org/hevc/dv84.mov' },
    @{ Name = 'HEVC_4K.mkv'; Url = 'https://samples.ffmpeg.org/4khdr/PE2_Leopard_4K.mkv' }
)
$samples += @(Get-Content -LiteralPath (Join-Path $projectRoot 'tests\media-samples.json') -Raw | ConvertFrom-Json)
foreach ($sample in $samples) {
    $target = Join-Path $sampleDirectory $sample.Name
    if (-not (Test-Path -LiteralPath $target)) { Invoke-WebRequest $sample.Url -OutFile $target }
}
& (Join-Path $projectRoot 'build.ps1') -Test
