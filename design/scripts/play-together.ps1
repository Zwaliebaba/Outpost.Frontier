# Your own server for an evening with others (G6.7); the guide is design/play-together.md.
# From the project's folder, on main:
#
#   powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1           the server
#   powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1 -Copy     the game as a folder for another PC
#   powershell -ExecutionPolicy Bypass -File design\scripts\play-together.ps1 -Report   what to send us after a problem
#
# The server: builds it and the game, asks once for the server's name and password (kept in
# OutpostServer.toml in Documents\My Games\OutpostFrontier), says which address the others type,
# and runs the server in this window until you type quit.
# It changes no setting of Windows (no firewall rule, no service, nothing that starts by itself)
# and nothing in the project's files.

param([switch]$Copy, [switch]$Report)

$ErrorActionPreference = 'Stop'

function Stop-Here([string]$why) {
    Write-Host ''
    Write-Host $why -ForegroundColor Yellow
    exit 1
}

$user = "$([Environment]::GetFolderPath('MyDocuments'))\My Games\OutpostFrontier"
$settings = "$user\OutpostServer.toml"
$log = "$user\OutpostServer.log"
$before = "$user\OutpostServer.before.log"
$errors = "$user\Accts\MultiPlayer\OutpostServerErrors.log"

# What went wrong, without the players' accounts, the certificate and the addresses. The folder
# for another PC has this script too, for this part only.
if ($Report) {
    $folder = "$env:TEMP\play-together-report"
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
    New-Item -ItemType Directory -Force $folder | Out-Null
    foreach ($file in $log, $before, $errors, "$user\FLSpew.txt") {
        if (-not (Test-Path $file)) { continue }
        $text = [IO.File]::ReadAllText($file)
        $text = $text -replace '(?i)(MultiPlayer[\\/]+)[0-9a-f]+-[0-9a-f]+', '$1<account>'
        $text = $text -replace '(?i)\b[0-9a-f]{8}(-[0-9a-f]{8}){3}\b', '<account>'
        $text = $text -replace '(?i)\b([0-9a-f]{2}:){31}[0-9a-f]{2}\b', '<certificate>'
        $text = $text -replace '\b\d{1,3}(\.\d{1,3}){3}\b(:\d+)?', '<address>'
        $text = $text -replace '\[[0-9a-fA-F:]+(%\w+)?\](:\d+)?', '<address>'
        $text = $text.Replace($env:USERPROFILE, '<you>').Replace($env:USERPROFILE.Replace('\', '\\'), '<you>')
        [IO.File]::WriteAllText("$folder\$(Split-Path -Leaf $file)", $text)
    }
    if (-not (Get-ChildItem $folder)) { Stop-Here 'There is nothing to send: neither the server nor the game has written a log yet.' }
    $zip = "$([Environment]::GetFolderPath('Desktop'))\play-together.zip"
    Compress-Archive -Force -Path "$folder\*" -DestinationPath $zip
    Write-Host 'Done. Please send the file play-together.zip from your desktop, and tell us what you saw and when.' -ForegroundColor Green
    exit 0
}

$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$release = "$repo\target\x86_64-pc-windows-msvc\release"
Set-Location $repo
$branch = git branch --show-current
if ($branch -ne 'main') {
    Stop-Here 'This folder is not on the branch main. Nothing was changed or started. Switch to main in Visual Studio Code, then paste the line again.'
}
$changes = git status --porcelain --untracked-files=no
if ($changes) {
    Stop-Here 'This folder has changes that are not committed. Nothing was changed or started. Commit or undo them, then paste the line again.'
}
if (-not $Copy -and (Get-Process OutpostServer -ErrorAction SilentlyContinue)) {
    Stop-Here 'A server is running already on this PC. Type quit in its window first.'
}

Write-Host 'Building the game and the server. The first time this takes a while.'
cargo build --locked --release -p outpost-frontier -p outpost-server --bins
if ($LASTEXITCODE -ne 0) { Stop-Here 'The game could not be built. If the game or the server is running, quit it and paste the line again. Otherwise please send us the text above.' }
cargo xtask catalog --out $release
if ($LASTEXITCODE -ne 0) { Stop-Here 'The game''s texts could not be built. Please send us the text above.' }

if ($Copy) {
    $folder = "$repo\target\play-together\OutpostFrontier"
    if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
    New-Item -ItemType Directory -Force $folder | Out-Null
    Write-Host 'Copying the game (about 900 MB).'
    Copy-Item -Recurse "$repo\outdir\*" $folder
    Copy-Item "$release\OutpostFrontier.exe", "$release\*.tcat" $folder
    # A PC without Visual Studio may not have this part of Microsoft's C++ runtime.
    Copy-Item "$([Environment]::SystemDirectory)\vcruntime140.dll" $folder
    Copy-Item $PSCommandPath $folder
    '@powershell -ExecutionPolicy Bypass -File "%~dp0play-together.ps1" -Report', '@pause' |
        Set-Content -Encoding ascii "$folder\Report a problem.cmd"
    Write-Host ''
    Write-Host "Done. Copy this folder to the other PC, for example with a USB stick:" -ForegroundColor Green
    Write-Host "  $folder"
    Write-Host 'There, start OutpostFrontier.exe in it with a double click.'
    exit 0
}

if (-not (Test-Path $settings)) {
    Write-Host ''
    Write-Host 'This is the server''s first start.' -ForegroundColor Green
    $name = (Read-Host 'The server''s name, as the others see it').Trim()
    if (-not $name) { $name = 'Outpost:Frontier' }
    $password = (Read-Host 'Its password, which the others type to join (Enter for none)').Trim()
    $quote = { param($text) '"' + $text.Replace('\', '\\').Replace('"', '\"') + '"' }
    New-Item -ItemType Directory -Force $user | Out-Null
    # The server starts in outdir, where the game's data is.
    [IO.File]::WriteAllLines($settings, [string[]]@(
        '# Your server. Change it while the server is stopped. Every setting is explained in'
        '# apps\outpost-server\OutpostServer.example.toml in the project.'
        '[server]'
        "name = $(& $quote $name)"
        "password = $(& $quote $password)"
        'max_players = 8'
        '# false: only who has played here before gets in.'
        'allow_new_players = true'
        '# true: players can damage each other.'
        'allow_pvp = false'
        ''
        '[network]'
        'port = 14041'
        ''
        '[paths]'
        'install_dir = "."'
        ''
        '[log]'
        "file = $(& $quote $log)"
    ))
}
if (Test-Path $log) { Move-Item -Force $log $before }

$exe = "$release\OutpostServer.exe"
$port = [regex]::Match([IO.File]::ReadAllText($settings), '(?m)^\s*port\s*=\s*(\d+)').Groups[1].Value
$suffix = if ($port -and $port -ne '14041') { ":$port" } else { '' }
Write-Host ''
Write-Host 'In the game: MULTIPLAYER, then Add server..., and type' -ForegroundColor Green
Write-Host "  on this PC                      127.0.0.1$suffix"
Get-NetIPConfiguration | Where-Object { $_.IPv4DefaultGateway } | ForEach-Object {
    Write-Host "  on another PC in this house     $($_.IPv4Address[0].IPAddress)$suffix"
    if ($_.NetProfile.NetworkCategory -eq 'Public') {
        Write-Host "Windows treats the network ""$($_.NetProfile.Name)"" as public and keeps the other PCs out. If it is your own network at home, set it to private: Settings > Network & internet > Properties." -ForegroundColor Yellow
    }
}
$blocked = Get-NetFirewallApplicationFilter -Program $exe -ErrorAction SilentlyContinue | Get-NetFirewallRule |
    Where-Object { $_.Enabled -eq 'True' -and $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' }
if ($blocked) {
    Write-Host 'The Windows firewall blocks the server: someone answered its question with Cancel. The guide says how to change that (Allow an app through firewall).' -ForegroundColor Yellow
}
Write-Host ''
Write-Host 'If Windows asks whether the server may use the network, tick private networks only and choose Allow.'
Write-Host 'To stop the server, type quit here and press Enter: it saves everybody first.' -ForegroundColor Green
Write-Host ''

Set-Location "$repo\outdir"
# What the server writes to its error output is no error of this script.
$ErrorActionPreference = 'Continue'
& $exe --config $settings
if ($LASTEXITCODE -ne 0) { Stop-Here 'The server did not end well. Please run the same line with -Report at its end and send us the file, with the text above.' }
Write-Host 'The server is stopped and everybody is saved.' -ForegroundColor Green
