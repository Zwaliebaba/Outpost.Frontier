# P6.0 spike: the C++ server and one C++ client on this machine. Every stage writes a line
# "STAGE n: ..." into the log; the step fails at the first stage that is not reached.
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$run = "$env:RUNNER_TEMP\run"
$out = "$env:RUNNER_TEMP\p60"
$port = 2302
$spew = "$env:LOCALAPPDATA\OutpostFrontier\FLSpew.txt"
$user = "$env:USERPROFILE\Documents\My Games\OutpostFrontier"
New-Item -ItemType Directory -Force $out, "$user\Accts\MultiPlayer" | Out-Null

Add-Type -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Win {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr d, int id);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int n);
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);
  // A relative move of the real mouse, which DirectInput reports to the client.
  public static void Nudge(int dx) { mouse_event(1, dx, 0, 0, UIntPtr.Zero); }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, StringBuilder l, uint f, uint ms, out IntPtr r);
  public static List<IntPtr> Of(uint pid) {
    var r = new List<IntPtr>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid) r.Add(h); return true; }, IntPtr.Zero);
    return r;
  }
  public static bool Visible(IntPtr h) { return IsWindowVisible(h); }
  public static string Class(IntPtr h) { var c = new StringBuilder(256); GetClassName(h, c, 256); return c.ToString(); }
  // WM_GETTEXT, which reads another process's controls too; a hung window gives nothing.
  public static string Text(IntPtr h) {
    var t = new StringBuilder(65536); IntPtr r;
    SendMessageTimeout(h, 0x000D, (IntPtr)65536, t, 2, 2000, out r);
    return t.ToString();
  }
  public static List<IntPtr> Children(IntPtr d) {
    var r = new List<IntPtr>();
    EnumChildWindows(d, (h, l) => { r.Add(h); return true; }, IntPtr.Zero);
    return r;
  }
  public static int Id(IntPtr h) { return GetDlgCtrlID(h); }
  public static bool Click(IntPtr d, int id) {
    var b = GetDlgItem(d, id); if (b == IntPtr.Zero) return false;
    return PostMessage(b, 0x00F5, IntPtr.Zero, IntPtr.Zero);
  }
  public static void Close(IntPtr h) { PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero); }
  public static void Minimize(IntPtr h) { ShowWindow(h, 6); }
  public static bool Front(IntPtr h) {
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
    SetForegroundWindow(h);
    return GetForegroundWindow() == h;
  }
}
"@

function Capture($name) {
  try {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save("$out\$name.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
  } catch { Write-Host "Desktop capture failed: $($_.Exception.Message)" }
}
function Describe($process) {
  foreach ($w in [Win]::Of([uint32]$process.Id)) {
    if (-not [Win]::Visible($w)) { continue }
    Write-Host "  window class=$([Win]::Class($w)) title='$([Win]::Text($w))'"
    foreach ($c in [Win]::Children($w)) {
      $text = [Win]::Text($c)
      if ($text) { Write-Host "    id=$([Win]::Id($c)) $([Win]::Class($c)): $($text.Trim())" }
    }
  }
}
# The dialogs of a process: the text into the log, then the first of the buttons that is there.
function Answer($process, $name, [int[]]$buttons) {
  foreach ($w in [Win]::Of([uint32]$process.Id)) {
    if ([Win]::Visible($w) -and [Win]::Class($w) -eq '#32770') {
      $text = ([Win]::Children($w) | ForEach-Object { [Win]::Text($_) } | Where-Object { $_ }) -join ' | '
      $pressed = $buttons | Where-Object { [Win]::Click($w, $_) } | Select-Object -First 1
      Write-Host "${name}: dialog '$([Win]::Text($w))': $text; button pressed: $pressed"
    }
  }
}
function Finish($server, $client, $code) {
  if ($client -and -not $client.HasExited) { Describe $client; Stop-Process -Id $client.Id -Force }
  if ($server -and -not $server.HasExited) {
    Describe $server
    foreach ($w in [Win]::Of([uint32]$server.Id)) { if ([Win]::Visible($w)) { [Win]::Close($w) } }
    for ($i = 0; $i -lt 30 -and -not $server.WaitForExit(1000); $i++) { }
    Write-Host "server closed by itself: $($server.HasExited)"
    if (-not $server.HasExited) { Stop-Process -Id $server.Id -Force }
  }
  Start-Sleep 1
  if (Test-Path $spew) { Copy-Item $spew "$out\FLSpew.txt"; Write-Host '--- FLSpew.txt, the end'; Get-Content $spew -Tail 40 | Write-Host }
  if (Test-Path "$out\server.log") { Write-Host '--- server.log'; Get-Content "$out\server.log" -Tail 60 | Write-Host }
  if (Test-Path 'C:\OutpostServerErrors.log') { Write-Host '--- OutpostServerErrors.log'; Get-Content 'C:\OutpostServerErrors.log' -Tail 40 | Write-Host }
  if (Test-Path $spew) { Write-Host '--- FLSpew.txt, the connection'; Select-String -Path $spew -Pattern 'MP Connect|Connect|LoginMgr|DirectPlay|NeuronRuntime' | Select-Object -Last 30 | ForEach-Object { Write-Host "  $($_.Line)" } }
  # What the firewall saw on the server's and the client's UDP ports, by kind and count.
  $fw = "$env:SystemRoot\system32\LogFiles\Firewall\pfirewall.log"
  if (Test-Path $fw) {
    Write-Host '--- the firewall on DirectPlay''s ports'
    Get-Content $fw | Where-Object { $_ -match ' UDP ' -and $_ -match ' (2302|6073|23\d\d) ' } |
      ForEach-Object { ($_ -split ' ')[2, 4, 5, 6, 7] -join ' ' } | Group-Object | Sort-Object Count -Descending | Select-Object -First 25 |
      ForEach-Object { Write-Host "  $($_.Count) x $($_.Name)" }
  }
  Write-Host '--- the server''s files'
  Get-ChildItem "$user\Accts" -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  $($_.Length) $($_.Extension)" }
  exit $code
}

# The server's saved configuration, as CServerConfigDlg::OnOK writes it: version 3, the name,
# the description, the password (UTF-16, fixed widths), new players allowed, not reported to
# the list server, 16 players, no PvP.
$cfg = New-Object System.IO.MemoryStream
$w = New-Object System.IO.BinaryWriter $cfg
function Wide($text, $count) {
  $bytes = New-Object byte[] ($count * 2)
  $t = [System.Text.Encoding]::Unicode.GetBytes($text)
  [Array]::Copy($t, $bytes, $t.Length)
  $w.Write($bytes)
}
$w.Write([int]3)
Wide 'P60' 0x21
Wide 'P6.0 spike' 0x81
Wide '' 0x11
$w.Write([byte]1); $w.Write([byte]0); $w.Write([int]16); $w.Write([byte]0)
$w.Flush()
if ($cfg.Length -ne 369) { throw "the configuration has $($cfg.Length) bytes" }
[System.IO.File]::WriteAllBytes("$user\Accts\MultiPlayer\OutpostServer.cfg", $cfg.ToArray())
"[PerfVersion]`nversion=5`nSkipMachineWarnings=TRUE`n" | Set-Content -NoNewline "$user\PerfOptions.ini"
[System.Windows.Forms.Cursor]::Position = New-Object System.Drawing.Point(0, 0)

# Stage 1: the server without its dialog reaches "Server running, ready for log in."
$server = Start-Process "$run\OutpostServer.exe" -ArgumentList "/L$out\server.log", '/C', "/P$port" -WorkingDirectory $run -PassThru
$running = $false
for ($t = 1; $t -le 240 -and -not $running; $t++) {
  if ($server.WaitForExit(1000)) { Write-Host "STAGE 1: the server ended after $t s, exit code $($server.ExitCode)"; Finish $server $null 1 }
  # Its own configuration dialog should not show (/C); after 20 s its OK button is pressed.
  if ($t -ge 20 -and $t % 5 -eq 0) { Answer $server 'server' 1, 6 }
  foreach ($top in [Win]::Of([uint32]$server.Id)) {
    if (-not [Win]::Visible($top)) { continue }
    foreach ($c in [Win]::Children($top)) { if ([Win]::Text($c) -match 'Server running') { $running = $true } }
  }
}
Capture 'server'
if (-not $running) { Write-Host 'STAGE 1: not reached in 240 s'; Finish $server $null 1 }
Write-Host "STAGE 1: the server runs after $t s"
Get-NetUDPEndpoint -OwningProcess $server.Id -ErrorAction SilentlyContinue | Format-Table LocalAddress, LocalPort -AutoSize | Out-String | Write-Host
# DirectPlay binds the port on each adapter's own address and not on 127.0.0.1.
$address = Get-NetUDPEndpoint -OwningProcess $server.Id -LocalPort $port -ErrorAction SilentlyContinue |
  Where-Object LocalAddress -match '^\d+\.' | Select-Object -First 1 -ExpandProperty LocalAddress
if (-not $address) { Write-Host 'STAGE 1: the server listens on no IPv4 address'; Finish $server $null 1 }
Write-Host 'the client joins the server at this machine''s own address'
foreach ($top in [Win]::Of([uint32]$server.Id)) { if ([Win]::Visible($top)) { [Win]::Minimize($top) } }

# Stages 2 and 3: the client, its script's screens as they come.
$client = Start-Process "$run\OutpostFrontier.exe" -ArgumentList "+S${address}:$port", '+oracle', "`"$PWD\spike\p60\session.txt`"", "`"$out\client`"" -WorkingDirectory $run -PassThru
$fronted = $false
$code = 'timeout'
for ($t = 1; $t -le 600; $t++) {
  # The script's `cursor` line puts the pointer somewhere, but the client's windows learn it
  # from a mouse move only (win3d.cpp, event 5, sets the ray a table finds its row with): the
  # real mouse goes two steps to and fro all the time.
  for ($i = 0; $i -lt 10 -and -not $client.HasExited; $i++) {
    if ($fronted) { [Win]::Nudge($(if ($i % 2) { -2 } else { 2 })) }
    Start-Sleep -Milliseconds 100
  }
  if ($client.HasExited) { $code = $client.ExitCode; break }
  Answer $client 'client' 6, 1
  if ($server.HasExited) { Write-Host "the server ended after $t s of the client, exit code $($server.ExitCode)"; break }
  if (-not $fronted) {
    $main = [Win]::Of([uint32]$client.Id) | Where-Object { [Win]::Visible($_) -and [Win]::Class($_) -eq 'OutpostFrontier' } | Select-Object -First 1
    if ($main) { $fronted = $true; Write-Host "client t=$t s: foreground $([Win]::Front($main))" }
  }
  if ($t % 60 -eq 0) { Capture "client_$t" }
  if ($t -eq 40) {
    Write-Host "client's UDP ports: $((Get-NetUDPEndpoint -OwningProcess $client.Id -ErrorAction SilentlyContinue | ForEach-Object { "$($_.LocalAddress):$($_.LocalPort)" }) -join ' ')"
  }
}
if ($code -eq 'timeout') { Capture 'client_end' }
Write-Host "client: exit $code after $t s"

$session = "$out\client\session.jsonl"
if (-not (Test-Path $session)) { Write-Host 'STAGE 2: the client wrote no session'; Finish $server $client 1 }
$screens = Get-Content $session | Select-String '"rec":\s*"screen"' | ForEach-Object { $_.Line }
$screens | ForEach-Object { Write-Host "  $_" }
Write-Host '--- the script''s lines that did not succeed, and the last ones'
Get-Content $session | Select-String '"timeout"|"ok":\s*false' | ForEach-Object { Write-Host "  $($_.Line)" }
Get-Content $session -Tail 12 | ForEach-Object { Write-Host "  $_" }
# The server table before and after the click, as text: per band of 8 lines of the shot the
# bright pixels and their mean colour. A server is a band of text under the headers; a selected
# row's text has another colour (page_server_select.cpp, SetCell's styles 0x3343 and 0x69f5).
function Bands($path) {
  $b = [System.IO.File]::ReadAllBytes($path)
  $at = [BitConverter]::ToInt32($b, 10); $width = [BitConverter]::ToInt32($b, 18); $height = [BitConverter]::ToInt32($b, 22)
  $size = [BitConverter]::ToInt16($b, 28) / 8; $stride = [math]::Ceiling($width * $size / 4) * 4
  $up = $height -gt 0; $height = [math]::Abs($height)
  $bands = @()
  for ($top = 144; $top -lt 560; $top += 8) {
    $n = 0; $sum = 0, 0, 0
    for ($y = $top; $y -lt $top + 8; $y++) {
      $line = $at + $stride * $(if ($up) { $height - 1 - $y } else { $y })
      for ($x = 80; $x -lt 940; $x++) {
        $i = $line + $x * $size
        if ($b[$i] + $b[$i + 1] + $b[$i + 2] -gt 330) { $n++; $sum[0] += $b[$i + 2]; $sum[1] += $b[$i + 1]; $sum[2] += $b[$i] }
      }
    }
    $bands += "y$top n=$n" + $(if ($n) { " rgb $([int]($sum[0] / $n)),$([int]($sum[1] / $n)),$([int]($sum[2] / $n))" })
  }
  $bands
}
$before = Get-ChildItem "$out\client\shot_*_servers-later.bmp" | Select-Object -First 1
$after = Get-ChildItem "$out\client\shot_*_server-picked.bmp" | Select-Object -First 1
if ($before -and $after) {
  $one = Bands $before.FullName; $two = Bands $after.FullName
  Write-Host '--- the server table before the click | after it'
  for ($i = 0; $i -lt $one.Count; $i++) { Write-Host "  $($one[$i]) | $($two[$i])$(if ($one[$i] -ne $two[$i]) { '  differs' })" }
}
Get-Content $session | Select-String '"text":\s*"(click Connect|click SelectServer|clickat |click text)' | ForEach-Object { Write-Host "  $($_.Line)" }
$joined = [bool]($screens -match '"kind":\s*"menu",\s*"id":\s*9\b')
# The room of frame 0 is the menu's own intro base.
$base = [bool](($screens | Where-Object { $_ -notmatch '"frame":\s*0,' }) -match '"kind":\s*"room"')
# The texts on the screens, since the pictures stay in the artifact.
$tree = "$out\client\tree.jsonl"
if (Test-Path $tree) {
  $wanted = $false
  foreach ($line in Get-Content $tree) {
    if ($line -match '"rec":\s*"dump"') {
      $wanted = $line -match '"label":\s*"(notice|lan-or-internet|servers-later|launch|space|server-picked|characters|create|characters-made|character-picked|base|base-later)"'
      if ($wanted) { Write-Host "--- screen $($Matches[1])" }
    } elseif ($wanted -and $line -match '"name":\s*"(Connect|NewCharacter|LoadCharacter)".*?"flags":\s*(\d+)') { Write-Host "    button $($Matches[1]), flags $($Matches[2])"
    } elseif ($wanted -and $line -match '"text":\s*"([^"]+)"') { Write-Host "    $($Matches[1])" }
  }
}
Write-Host "STAGE 2: logged in on the server: $joined"
Write-Host "STAGE 3: in a base's room: $base"
Write-Host "beyond: in space: $([bool]($screens -match '"kind":\s*"client",\s*"id":\s*2\b'))"
Finish $server $client ([int](-not ($joined -and $base)))
