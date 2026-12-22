# Gate G5.4's screenshot set at default detail on the owner's machine (decision O62; owner,
# 2026-12-03: "Yes, on your machine"). The procedure is design/g54-runbook.md.
#
# The same scenes as CI's set (crates/game-app/tests/fixtures/screenshot_set.txt), run in the
# C++ client and then in the port's client from the same user folders, both with the graphics
# options the C++ client seeds on this machine at its first start (NnPreferences::
# SeedGraphicsDefaults from the machine's graphics score), then compared by game-app's
# tests/screenshot_set.rs, which writes the side-by-side images and report.md.
#
# Every file this writes is made from the game data: keep -Out outside the repository.
#
#   .\design\scripts\g54-screenshot-set.ps1 -Bin <run folder>\bin -Out C:\g54
#
# -Bin is the folder of the C++ client's OutpostFrontier.exe in an oracle run folder
# (reference-build.md sections 3 and 8: its INI files and .fl templates beside it, no startup
# movies). The port's release build is copied into it as OutpostFrontierPort.exe with its text
# catalogs, as CI does. The script removes and rewrites the per-user folder
# (Documents\My Games\OutpostFrontier) and the client's registry key: it saves both first and
# puts them back at the end.

param(
    [Parameter(Mandatory)] [string]$Bin,
    [Parameter(Mandatory)] [string]$Out,
    # Seconds a run may take before it is killed.
    [int]$Timeout = 600
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$Bin = (Resolve-Path $Bin).Path
$scripts = "$repo\CppSource\OutpostFrontier\oracle"
$user = "$env:USERPROFILE\Documents\My Games\OutpostFrontier"
$regKey = 'HKCU:\Software\Microsoft\Microsoft Games\OutpostFrontier'
if (-not (Test-Path "$Bin\OutpostFrontier.exe")) { throw "no OutpostFrontier.exe in $Bin" }
# The C++ client's screenshots read the back buffer, which its renderer gives only with this
# option (reference-build.md section 8): set in the run folder's INI when it is not there yet.
$engine = "$Bin\NeuronComponents.ini"
if (-not (Select-String -Path $engine -Pattern '^\s*LOCKABLE_BACKBUFFER\s*=\s*true' -Quiet)) {
    (Get-Content $engine) -replace '^\[RenderPipeline\]', "[RenderPipeline]`r`nLOCKABLE_BACKBUFFER = true" | Set-Content -Encoding ascii $engine
}
if (-not (Test-Path "$Bin\newplayer.fl")) { throw "no newplayer.fl in $Bin (the run folder's .fl templates)" }
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path
if ($Out.StartsWith($repo, [StringComparison]::OrdinalIgnoreCase)) { throw "-Out must be outside the repository (AGENTS.md)" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing

# The port's client beside the C++ client, as CI's step "Run the port's client" places it.
Push-Location $repo
try {
    cargo build --locked --release -p outpost-frontier
    if ($LASTEXITCODE -ne 0) { throw 'the port did not build' }
    Copy-Item target\x86_64-pc-windows-msvc\release\OutpostFrontier.exe "$Bin\OutpostFrontierPort.exe" -Force
    cargo xtask catalog --out "$Bin"
    if ($LASTEXITCODE -ne 0) { throw 'the text catalogs were not built' }
} finally { Pop-Location }

# The owner's own per-user state, put back at the end.
$saved = "$Out\saved-user-state"
Remove-Item $saved -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $saved | Out-Null
if (Test-Path $user) { Copy-Item $user "$saved\user" -Recurse -Force }
if (Test-Path $regKey) { reg export 'HKCU\Software\Microsoft\Microsoft Games\OutpostFrontier' "$saved\client.reg" /y | Out-Null }

function Run($exe, $name, $script) {
    $dir = "$Out\$name"
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $dir | Out-Null
    # The pointer parked in the screen corner, as for CI's runs (reference-build.md section 8).
    [System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(0, 0)
    $start = Get-Date
    $p = Start-Process -FilePath "$Bin\$exe" -ArgumentList '+oracle', "`"$scripts\$script`"", "`"$dir`"" -WorkingDirectory $Bin -PassThru
    if (-not $p.WaitForExit($Timeout * 1000)) { taskkill /T /F /PID $p.Id | Out-Null; $code = 'timeout' } else { $code = $p.ExitCode }
    Write-Host "$name ($exe, $script): exit $code after $([int]((Get-Date) - $start).TotalSeconds) s"
}

# CI's SpaceSave (client-oracle.yml): the newest save moved to space in he01 at $Pos, with the
# new player's ship from newplayer.fl.
function SpaceSave([string]$Pos) {
    $save = Get-ChildItem $user -Recurse -Filter 'AutoSave.fl' | Select-Object -First 1
    if (-not $save) { throw 'SpaceSave: no AutoSave.fl' }
    $ship = @()
    $template = ''
    foreach ($l in Get-Content "$Bin\newplayer.fl") {
        if ($l -match '^\s*\[(.+)\]') { $template = $Matches[1] }
        if ($template -eq 'Player' -and $l -match '^\s*(ship_archetype|equip|cargo)\s*=') { $ship += $l.Trim() }
    }
    $section = ''
    $lines = foreach ($l in Get-Content $save.FullName) {
        if ($l -match '^\s*\[(.+)\]') { $section = $Matches[1] }
        if ($section -ne 'Player') { $l; continue }
        if ($l -match '^\s*(base|last_base|location|pos|rotate|ship_archetype|equip|cargo)\s*=') { continue }
        if ($l -match '^\s*system\s*=') { 'system = he01'; "pos = $Pos"; 'rotate = 0,0,0'; $ship; continue }
        $l
    }
    $lines | Set-Content -Encoding ascii $save.FullName
    $save.LastWriteTime = Get-Date
}

try {
    # 1. The default detail: the C++ client on a fresh per-user state seeds its graphics
    #    options from this machine's score and saves PerfOptions.ini at start-up
    #    (engine_init.cpp). That file, with the machine warnings skipped, is every run's.
    Remove-Item $regKey -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item $user -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $user | Out-Null
    Run 'OutpostFrontier.exe' 'seed' 'menu_walk.txt'
    if (-not (Select-String -Path "$user\PerfOptions.ini" -Pattern '^\s*star_sphere\s*=' -Quiet -ErrorAction SilentlyContinue)) {
        throw 'the C++ client wrote no seeded PerfOptions.ini; see design/g54-runbook.md, section 3'
    }
    $perf = (Get-Content "$user\PerfOptions.ini") -replace '^SkipMachineWarnings=.*', 'SkipMachineWarnings=TRUE'
    $perf | Set-Content -Encoding ascii "$Out\PerfOptions-default.ini"
    Write-Host 'The default detail:'
    $perf | Where-Object { $_ -match '=' } | Write-Host

    # 2. The C++ runs, as CI's: basic play from a fresh user folder (the main menu, combat),
    #    the load of its first-base save (a base room), then space and the nebula from that
    #    save. Each run's user folder as it starts is kept for the port's run.
    Remove-Item $user -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $user | Out-Null
    Copy-Item "$Out\PerfOptions-default.ini" "$user\PerfOptions.ini"
    $runs = @(
        @{ Name = 'bp1'; Script = 'basic_play.txt'; Pos = $null },
        @{ Name = 'l1'; Script = 'load_game.txt'; Pos = $null },
        @{ Name = 'e1'; Script = 'environment_visit.txt'; Pos = '-33267,0,-26300' },
        @{ Name = 'neb1'; Script = 'environment_visit.txt'; Pos = '-7460,0,63000' }
    )
    foreach ($r in $runs) {
        if ($r.Pos) { SpaceSave $r.Pos }
        Copy-Item "$Out\PerfOptions-default.ini" "$user\PerfOptions.ini" -Force
        $start = "$Out\user-start-$($r.Name)"
        Remove-Item $start -Recurse -Force -ErrorAction SilentlyContinue
        Copy-Item $user $start -Recurse -Force
        Run 'OutpostFrontier.exe' $r.Name $r.Script
    }

    # 3. The port's runs, each from its C++ run's starting user folder.
    foreach ($r in $runs) {
        Remove-Item $user -Recurse -Force -ErrorAction SilentlyContinue
        Copy-Item "$Out\user-start-$($r.Name)" $user -Recurse -Force
        Run 'OutpostFrontierPort.exe' "port-$($r.Name)" $r.Script
    }
} finally {
    # The owner's per-user state back.
    Remove-Item $user -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path "$saved\user") { Copy-Item "$saved\user" $user -Recurse -Force }
    Remove-Item $regKey -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path "$saved\client.reg") { reg import "$saved\client.reg" 2>$null }
}

# 4. The comparison and its report: $Out\screenshot-set\report.md and one image per scene.
Push-Location $repo
try {
    $env:OUTPOST_CLIENT_ORACLE_ROOT = $Out
    $env:OUTPOST_PORT_RUNS = 'port-bp1 port-l1 port-e1 port-neb1'
    cargo test --locked -p game-app --test screenshot_set -- --nocapture
    $code = $LASTEXITCODE
} finally {
    Remove-Item Env:OUTPOST_CLIENT_ORACLE_ROOT, Env:OUTPOST_PORT_RUNS -ErrorAction SilentlyContinue
    Pop-Location
}
Write-Host "The report: $Out\screenshot-set\report.md"
exit $code
