# Installs an older YTMusic over the installed one, then updates it from inside the
# app to the newest published version, checking that settings and history survive.
#   -Old: an older installer with the updater in it   -Cdp: runs JS in the window
param([Parameter(Mandatory)][string]$Old, [Parameter(Mandatory)][string]$Cdp, [Parameter(Mandatory)][string]$Want)
$ErrorActionPreference = 'Stop'
$exe = "$env:LOCALAPPDATA\YTMusic\ytmusic.exe"
$data = "$env:LOCALAPPDATA\com.peltekovski.ytmusic"
function Test-That($what, $ok) { if ($ok) { "PASS  $what" } else { "FAIL  $what"; $script:failed = $true } }
function Get-Version { (Get-Item $exe).VersionInfo.ProductVersion }
function Get-State { foreach ($f in 'settings.json', 'history.json') { if (Test-Path "$data\$f") { (Get-FileHash "$data\$f").Hash } else { 'none' } } }

if (Get-Process ytmusic -ErrorAction SilentlyContinue) { 'STOPPED  YTMusic is open. Close it and run this again.'; exit 1 }
"Installed now: $(if (Test-Path $exe) { Get-Version } else { 'nothing' })"
$before = "$(Get-State)"
Start-Process $Old -ArgumentList '/S' -Wait
"Old version installed: $(Get-Version)"
Test-That 'old version differs from the new one' ((Get-Version) -ne $Want)

$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9333'
$app = Start-Process $exe -PassThru
Start-Sleep 8
$card = node $Cdp "return document.getElementById('update-card').hidden ? 'no offer' : document.getElementById('update-title').textContent"
Test-That "offered at start: $card" ("$card" -like "*$Want*")
$null = node $Cdp "document.getElementById('update-install').click()"
# 112 MB on a slow line; ten minutes is the point where something is wrong.
$end = (Get-Date).AddMinutes(10)
while ((Get-Date) -lt $end -and -not ((Get-Version) -eq $Want -and (Get-Process ytmusic -ErrorAction SilentlyContinue | Where-Object Id -ne $app.Id))) {
  Start-Sleep 2
  if (-not $app.HasExited) { $note = node $Cdp "return document.getElementById('update-note').textContent" 2>$null; if ($note -and "$note" -notlike '*Downloading*') { "The app says: $note"; break } }
}
Start-Sleep 5
Test-That "updated to $(Get-Version)" ((Get-Version) -eq $Want)
$new = @(Get-Process ytmusic -ErrorAction SilentlyContinue)
Test-That 'the new version started by itself, once' ($new.Count -eq 1 -and $new[0].Id -ne $app.Id)
Test-That 'settings and history unchanged' ("$(Get-State)" -eq $before)
Test-That 'tools are in place' ((Test-Path "$env:LOCALAPPDATA\YTMusic\tools\ffmpeg.exe") -and (Test-Path "$env:LOCALAPPDATA\YTMusic\tools\deno.exe"))
$entry = @(Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' | Where-Object DisplayName -eq 'YTMusic')
Test-That "Windows lists it once, as $($entry.DisplayVersion)" ($entry.Count -eq 1 -and $entry[0].DisplayVersion -eq $Want)
$new | ForEach-Object { $null = $_.CloseMainWindow() }
Start-Sleep 3
Test-That 'closes normally' (-not (Get-Process ytmusic -ErrorAction SilentlyContinue))
if ($failed) { 'RESULT  FAILED' } else { 'RESULT  ALL PASSED' }
