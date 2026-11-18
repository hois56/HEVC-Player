param([switch]$Zip,[switch]$Test)
$ErrorActionPreference='Stop'
$repo=$PSScriptRoot
$localCargo=Join-Path $repo '.tools\cargo\bin\cargo.exe'
if (Test-Path -LiteralPath $localCargo) {
    $env:CARGO_HOME=Join-Path $repo '.tools\cargo'
    $env:RUSTUP_HOME=Join-Path $repo '.tools\rustup'
    $env:PATH="$(Split-Path $localCargo);$env:PATH"
    $llvm=Get-ChildItem (Join-Path $repo '.tools') -Directory -Filter 'llvm-mingw*' | Select-Object -First 1
    if ($llvm) {
        $env:PATH="$(Join-Path $llvm.FullName 'bin');$env:PATH"
        $target='x86_64-pc-windows-gnu'
        $sysroot=(& rustc --print sysroot).Trim()
        $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=Join-Path $sysroot "lib\rustlib\$target\bin\rust-lld.exe"
        $env:RUSTFLAGS='-C linker-flavor=ld.lld -C link-self-contained=yes'
    }
}
$manifest=Join-Path $PSScriptRoot 'Cargo.toml'
if ($Test) {
    & cargo test --locked --manifest-path $manifest
    if ($LASTEXITCODE) {throw 'Player tests failed'}
}
& cargo build --release --locked --manifest-path $manifest
if ($LASTEXITCODE) {throw 'Player build failed'}
$runtime=Join-Path $repo 'runtime'
$out=Join-Path $repo 'target\publish\HEVCPlayer'
$null=New-Item -ItemType Directory -Force $out
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\HEVCPlayer.exe') -Destination $out -Force
foreach($dir in 'libvlc','ffmpeg'){
    $src=Join-Path $runtime $dir
    if (!(Test-Path -LiteralPath $src)) {throw "runtime 폴더에서 $dir 구성 요소를 찾지 못했습니다."}
    # Preserve the timestamps VLC's native plugin cache was built against.
    & robocopy $src (Join-Path $out $dir) /E /COPY:DAT /DCOPY:T /XJ /XF *.lib /NFL /NDL /NJH /NJS /NP | Out-Null
    if ($LASTEXITCODE -ge 8) {throw "Copy failed for $src"}
}
$licenses=Join-Path $out 'licenses'
$null=New-Item -ItemType Directory -Force $licenses
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'assets/fonts/LICENSE') -Destination (Join-Path $licenses 'Pretendard-OFL.txt') -Force
foreach($file in 'LGPL-2.1.txt','FFMPEG-GPL-3.0.txt','FFMPEG-BUILD-README.txt'){Copy-Item -LiteralPath (Join-Path $repo "licenses\$file") $licenses -Force}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'THIRD-PARTY-NOTICES.txt') $out -Force
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'README.md') (Join-Path $out '사용안내.md') -Force
$targetTriple=((& rustc -vV | Select-String '^host: ').ToString() -replace '^host: ','')
$metadata=(& cargo metadata --locked --format-version 1 --filter-platform $targetTriple --manifest-path $manifest) -join [Environment]::NewLine | ConvertFrom-Json
if ($LASTEXITCODE) {throw 'Cargo metadata failed'}
foreach($pkg in $metadata.packages | Where-Object source){
    $licFiles=Get-ChildItem -LiteralPath (Split-Path $pkg.manifest_path) -File | Where-Object Name -Match '^(LICENSE|COPYING|UNLICENSE)'
    foreach($file in $licFiles){ Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $licenses "$($pkg.name)-$($pkg.version)-$($file.Name)") -Force }
}
$rustLicenses=Join-Path ((& rustc --print sysroot).Trim()) 'share\doc\rust'
if(Test-Path -LiteralPath (Join-Path $rustLicenses 'COPYRIGHT-library.html')){
    Copy-Item -LiteralPath (Join-Path $rustLicenses 'COPYRIGHT-library.html') (Join-Path $licenses 'rust-COPYRIGHT-library.html') -Force
}
foreach($f in 'COPYRIGHT','LICENSE-APACHE','LICENSE-MIT'){if(Test-Path -LiteralPath (Join-Path $rustLicenses $f)){Copy-Item -LiteralPath (Join-Path $rustLicenses $f) (Join-Path $licenses "rust-$f") -Force}}
if($Test){
    & cargo test --locked --manifest-path $manifest -- --ignored --test-threads=1
    if($LASTEXITCODE){throw 'Native playback and export integration tests failed'}
}
if($Zip){
    $version=(Get-Item -LiteralPath (Join-Path $out 'HEVCPlayer.exe')).VersionInfo.ProductVersion
    $releaseDir=New-Item -ItemType Directory -Force (Join-Path $repo 'artifacts')
    $zipPath=Join-Path $releaseDir.FullName "HEVCPlayer-$version-x64.zip"
    $tmp=Join-Path $repo "target\HEVCPlayer-$PID.tmp.zip"
    try{
        [IO.Compression.ZipFile]::CreateFromDirectory($out,$tmp,[IO.Compression.CompressionLevel]::Optimal,$true)
        [IO.File]::Move($tmp,$zipPath,$true)
        $checksum=(Get-FileHash -LiteralPath $zipPath).Hash.ToLowerInvariant()
        ($checksum + '  ' + [IO.Path]::GetFileName($zipPath)) | Set-Content -LiteralPath ([IO.Path]::ChangeExtension($zipPath, '.sha256.txt'))
    }finally{if(Test-Path -LiteralPath $tmp){Remove-Item -LiteralPath $tmp}}
}
Write-Output (Join-Path $out 'HEVCPlayer.exe')

