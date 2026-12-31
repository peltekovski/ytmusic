# Installs, damages, reinstalls and uninstalls YTMusic, checking the result each
# time, then leaves a clean install. Refuses to run over an existing one.
param([Parameter(Mandatory)] $Scratch, [Parameter(Mandatory)] $Cdp)
$ErrorActionPreference = 'Stop'
$src = Join-Path $PSScriptRoot '..\src-tauri'
$setup = (Get-ChildItem "$src\target\release\bundle\nsis\*-setup.exe").FullName
$app = "$env:LOCALAPPDATA\YTMusic"
$data = "$env:LOCALAPPDATA\com.peltekovski.ytmusic"
$music = Join-Path $Scratch 'installed-music'
if ((Test-Path $app) -or (Test-Path $data)) { throw "Already present: $app or $data" }

function Check($what, $ok) { "{0}  {1}" -f $(if ($ok) { 'PASS' } else { 'FAIL' }), $what }
function Install { $p = Start-Process $setup '/S' -PassThru; $null = $p.Handle; $p.WaitForExit(); $p.ExitCode }
function Tools-Match {
    $want = Get-ChildItem "$src\tools" -File | Get-FileHash | ForEach-Object { "$(Split-Path $_.Path -Leaf) $($_.Hash)" }
    $have = Get-ChildItem "$app\tools" -File | Get-FileHash | ForEach-Object { "$(Split-Path $_.Path -Leaf) $($_.Hash)" }
    -not (Compare-Object $want $have)
}
function Launch {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
    Start-Process "$app\ytmusic.exe"
    foreach ($i in 1..30) { Start-Sleep -Milliseconds 500; try { $null = Invoke-WebRequest http://127.0.0.1:9333/json -UseBasicParsing; Start-Sleep 2; return } catch {} }
    throw 'The app did not open.'
}
function Drive($js) { Set-Content "$Scratch\t.js" $js -Encoding utf8; & node $Cdp "@$Scratch\t.js" }
$get = "const T=window.__TAURI__.core; const s=(await T.invoke('start')).settings; const def=s.folder; s.folder=String.raw``$music``; await T.invoke('save_settings',{settings:s});"
$track = { param($id) "await T.invoke('download',{tracks:[{id:'$id',artist:'',title:'x',seconds:1}],playlist:null,again:true});" }
$own = { @(Get-Process | Where-Object { $_.Path -like "$app\*" -or $_.Path -like "$data\*" }) }

Check 'fresh install exits with 0' ((Install) -eq 0)
Check 'installed tools match the source' (Tools-Match)
Launch
Drive ($get + (& $track 'lXc8EHmFXOM') + "for(let i=0;i<300;i++){await new Promise(r=>setTimeout(r,200)); const d=await T.invoke('downloaded',{ids:['lXc8EHmFXOM']}); if(d.lXc8EHmFXOM) return [def,d.lXc8EHmFXOM]}")
Check 'installed app downloads a track' (Test-Path "$music\Bicep - Glue.mp3")

# Damage everything a reinstall should repair, with a download running.
Set-Content "$app\tools\ffprobe.exe" 'old'; Remove-Item "$app\tools\deno.exe"; Set-Content "$app\tools\avcodec-00.dll" 'left over'
Drive ($get + (& $track 'lXc8EHmFXOM') + 'await new Promise(r=>setTimeout(r,2500)); return 1') | Out-Null
"running before reinstall: $((& $own | ForEach-Object Name) -join ', ')"
Check 'reinstall over the running app exits with 0' ((Install) -eq 0)
Check 'reinstall replaced every tool, left none over' (Tools-Match)
Set-Content "$data\tools\yt-dlp.exe" 'damaged'
Launch
Check 'damaged working yt-dlp restored at start' ((Get-FileHash "$data\tools\yt-dlp.exe").Hash -eq (Get-FileHash "$src\tools\yt-dlp.exe").Hash)
Check 'history survived the reinstall' ((Get-Content "$data\history.json" -Raw) -match 'lXc8EHmFXOM')
$p = Get-Process ytmusic; $null = $p.CloseMainWindow(); $null = $p.WaitForExit(5000); Start-Sleep 1
Check 'nothing left running after closing' ((& $own).Count -eq 0)

Start-Process "$app\uninstall.exe" '/S'
foreach ($i in 1..40) { if (-not (Test-Path "$app\ytmusic.exe")) { break }; Start-Sleep -Milliseconds 500 }
Start-Sleep 1
Check 'uninstall removed the app and tools' (-not (Test-Path "$app\ytmusic.exe") -and -not (Test-Path "$app\tools"))
Check 'uninstall kept the music' (Test-Path "$music\Bicep - Glue.mp3")

Remove-Item -Recurse -Force $data   # only this test's settings and history: it did not exist at the start
Check 'clean install at the end' ((Install) -eq 0 -and (Tools-Match))
'FINISHED'
