# The port's window in front while a run lasts, for the steps of client-oracle.yml that start
# OutpostFrontierPort.exe. A script's held keys count only while the game has the keyboard (walk
# mode's `window_active`, as the C++ asks for the foreground window). While the game was a console
# program (PT139), the console window Windows opened for it took the front: port-wr1's player stood
# still in trial 51339565774. The C++ steps bring their client's window to the front once it is
# there; so does this one, and it looks again every second.
#
#   . "$PWD\.github\scripts\port_window.ps1"
#   if (-not (Wait-PortRun $p $name $limitMs)) { ... it did not end in time ... }

Add-Type -TypeDefinition @"
using System; using System.Text; using System.Runtime.InteropServices;
public static class PortWindow {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  static string Class(IntPtr h) { var c = new StringBuilder(256); GetClassName(h, c, 256); return c.ToString(); }
  // The process's visible window of the class, or none.
  public static IntPtr Of(uint pid, string name) {
    var found = IntPtr.Zero;
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && Class(h) == name) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  // What is in front, by class, title and process.
  public static string InFront() {
    var h = GetForegroundWindow();
    if (h == IntPtr.Zero) return "no window";
    uint pid; GetWindowThreadProcessId(h, out pid);
    var t = new StringBuilder(256); GetWindowText(h, t, 256);
    return string.Format("class={0} title={1} process={2}", Class(h), t, pid);
  }
  // The Alt key lets a process that is not in front bring a window there, as in the C++ steps.
  public static void Front(IntPtr h) {
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
    SetForegroundWindow(h);
  }
}
"@

# Waits for the end of the port's process $p, at most $limitMs; false when it has not ended by then.
# Its window is brought to the front when it appears and each time another one is in front, and each
# time a line says whether that worked. A window that is in front already gets nothing sent.
function Wait-PortRun($p, [string]$name, [int]$limitMs) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    $seen = $false; $told = 0
    while ($watch.ElapsedMilliseconds -lt $limitMs) {
        if ($p.WaitForExit(1000)) { return $true }
        $window = [PortWindow]::Of([uint32]$p.Id, 'OutpostFrontierWindow')
        if ($window -eq [IntPtr]::Zero) { continue }
        $t = [int]$watch.Elapsed.TotalSeconds
        if ([PortWindow]::GetForegroundWindow() -eq $window) {
            if (-not $seen) { $seen = $true; Write-Host "$name t=$t s: foreground True" }
            continue
        }
        $other = [PortWindow]::InFront()
        [PortWindow]::Front($window)
        Start-Sleep -Milliseconds 200
        $front = [PortWindow]::GetForegroundWindow() -eq $window
        # A window that keeps the front away would fill the log: ten lines a run say enough.
        $told++
        if ($told -le 10) {
            Write-Host "$name t=$t s: foreground $front, was $other"
            if (-not $front) { Write-Host "::warning::${name}: the port's window is not in front after $t s, the script's keys may be lost" }
        }
        $seen = $true
    }
    return $false
}
