# Downloads the bundled tools into src-tauri\tools and checks each one against
# the SHA-256 its publisher lists beside it. Run once before building, and again
# to bundle newer versions.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # the progress bar slows Invoke-WebRequest a lot
$dest = Join-Path $PSScriptRoot '..\src-tauri\tools'
$work = Join-Path ([IO.Path]::GetTempPath()) ("ytmusic-tools-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $dest, $work | Out-Null

function Get-Verified($base, $file, $sumsFile) {
    $out = Join-Path $work $file
    Invoke-WebRequest "$base/$file" -OutFile $out -UseBasicParsing
    $sumsPath = Join-Path $work "$file.sums"
    Invoke-WebRequest "$base/$sumsFile" -OutFile $sumsPath -UseBasicParsing
    $sums = Get-Content $sumsPath -Raw
    $actual = (Get-FileHash $out -Algorithm SHA256).Hash
    # Either "<hash>  <file>" lines or, for Deno, a listing that holds only one hash.
    $line = $sums -split "`n" | Where-Object { $_ -match ([regex]::Escape($file) + '\s*$') -and $_ -match '[0-9a-fA-F]{64}' } | Select-Object -First 1
    if (-not $line) { $line = $sums }
    $expected = [regex]::Match($line, '[0-9a-fA-F]{64}').Value
    if (-not $expected -or $actual -ne $expected) { throw "$file checksum: expected=$expected, got=$actual from $base" }
    Write-Host "OK $file $actual"
    return $out
}

try {
    $yt = Get-Verified 'https://github.com/yt-dlp/yt-dlp/releases/latest/download' 'yt-dlp.exe' 'SHA2-256SUMS'
    $dn = Get-Verified 'https://github.com/denoland/deno/releases/latest/download' 'deno-x86_64-pc-windows-msvc.zip' 'deno-x86_64-pc-windows-msvc.zip.sha256sum'
    $ff = Get-Verified 'https://github.com/BtbN/FFmpeg-Builds/releases/download/latest' 'ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip' 'checksums.sha256'

    Expand-Archive $dn (Join-Path $work 'deno')
    Expand-Archive $ff (Join-Path $work 'ffmpeg')
    $ffRoot = (Get-ChildItem (Join-Path $work 'ffmpeg') -Directory | Select-Object -First 1).FullName

    Get-ChildItem $dest -File | Remove-Item -Force
    Copy-Item $yt $dest
    Copy-Item (Join-Path $work 'deno\deno.exe') $dest
    Get-ChildItem (Join-Path $ffRoot 'bin') -File | Where-Object { $_.Name -ne 'ffplay.exe' } | Copy-Item -Destination $dest
    Copy-Item (Join-Path $ffRoot 'LICENSE.txt') (Join-Path $dest 'FFMPEG-LICENSE.txt')

    # The app compares this with the copy it keeps up to date in its data folder.
    $version = (& (Join-Path $dest 'yt-dlp.exe') --ignore-config --version | Select-Object -First 1).Trim()
    [IO.File]::WriteAllText((Join-Path $dest 'yt-dlp.version'), $version)
    Write-Host "yt-dlp $version"
    & (Join-Path $dest 'deno.exe') --version | Select-Object -First 1
    & (Join-Path $dest 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
} finally { Remove-Item -Recurse -Force $work }
Get-ChildItem $dest | Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,1)}} | Format-Table -AutoSize
