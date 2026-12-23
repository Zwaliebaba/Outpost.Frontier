# The game's frame times on the owner's machine (P6.6, decision O65 (4)); the guide is
# design/frame-times.md. From the project's folder, on main:
#
#   powershell -ExecutionPolicy Bypass -File design\scripts\frame-times.ps1
#
# It builds the measuring game (the feature `tick-profile`, P6.5) in a folder of its own,
# target\frame-times, so the normal build stays as it is; starts it and waits until it is quit;
# then puts frame-times.zip on the desktop: the game's tick_profile.jsonl (a line of numbers for
# each picture) and machine.txt (graphics card, resolution, refresh rate, the commit measured).
# With -Nebula at the end of the line the measuring game draws the volumetric nebula too (the
# feature `volumetric-nebula`, P6.4), and the file is frame-times-nebula.zip.
# It changes nothing in the project's files, switches no branch and fetches nothing: on another
# branch or with changes that are not committed it stops and says so.

param([switch]$Nebula)

$ErrorActionPreference = 'Stop'
$features = if ($Nebula) { 'tick-profile,volumetric-nebula' } else { 'tick-profile' }
$name = if ($Nebula) { 'frame-times-nebula' } else { 'frame-times' }

function Stop-Here([string]$why) {
    Write-Host ''
    Write-Host $why -ForegroundColor Yellow
    exit 1
}

$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
Set-Location $repo
$branch = git branch --show-current
if ($branch -ne 'main') {
    Stop-Here 'This folder is not on the branch main. Nothing was changed or started. Switch to main in Visual Studio Code, then paste the line again.'
}
$changes = git status --porcelain --untracked-files=no
if ($changes) {
    Stop-Here 'This folder has changes that are not committed. Nothing was changed or started. Commit or undo them, then paste the line again.'
}

$target = "$repo\target\frame-times"
$release = "$target\x86_64-pc-windows-msvc\release"
Write-Host 'Building the measuring game. The first time this takes a while.'
cargo build --locked --release -p outpost-frontier --features $features --target-dir $target
if ($LASTEXITCODE -ne 0) { Stop-Here 'The game could not be built. Please send us the text above.' }
cargo xtask catalog --out $release
if ($LASTEXITCODE -ne 0) { Stop-Here 'The game''s texts could not be built. Please send us the text above.' }

$user = "$([Environment]::GetFolderPath('MyDocuments'))\My Games\OutpostFrontier"
$log = "$user\tick_profile.jsonl"
$start = Get-Date
Write-Host ''
Write-Host 'The game starts now. Play for about ten minutes, then quit it from its menu. Leave this window open: it does the rest.' -ForegroundColor Green
$game = Start-Process -FilePath "$release\OutpostFrontier.exe" -WorkingDirectory "$repo\outdir" -PassThru
$game.WaitForExit()
if (-not (Test-Path $log) -or (Get-Item $log).LastWriteTime -lt $start -or (Get-Item $log).Length -eq 0) {
    Stop-Here 'The game has written no measurement. Please tell us, and what you saw.'
}

$machine = "$target\machine.txt"
$lines = @("commit $(git rev-parse HEAD)", "features $features")
$lines += Get-CimInstance Win32_VideoController | ForEach-Object {
    "graphics card $($_.Name), desktop $($_.CurrentHorizontalResolution) x $($_.CurrentVerticalResolution), $($_.CurrentRefreshRate) Hz"
}
$lines += Select-String -Path "$user\PerfOptions.ini" -Pattern '^size\s*=' -ErrorAction SilentlyContinue | ForEach-Object { "game $($_.Line)" }
$lines | Set-Content -Encoding ascii $machine
$zip = "$([Environment]::GetFolderPath('Desktop'))\$name.zip"
Compress-Archive -Force -Path $log, $machine -DestinationPath $zip

Write-Host ''
Write-Host "Done. Please send the file $name.zip from your desktop." -ForegroundColor Green
