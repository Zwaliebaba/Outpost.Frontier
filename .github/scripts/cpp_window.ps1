# The C++ client's window and dialogs while a run lasts, for the step of client-oracle.yml that
# runs the sky tour. As the other C++ steps do: a dialog of the client's (without an audio device it
# asks whether to go on without sound) gets its Yes button pressed, and the client's window is
# brought to the front once it is there.
#
#   . "$PWD\.github\scripts\cpp_window.ps1"
#   if (-not (Wait-CppRun $p $name $limitSeconds)) { ... it did not end in time ... }

Add-Type -TypeDefinition @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class CppWindow {
  delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr d, int id);
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  static string Class(IntPtr h) { var c = new StringBuilder(256); GetClassName(h, c, 256); return c.ToString(); }
  // The process's visible windows of the class.
  public static List<IntPtr> Of(uint pid, string name) {
    var found = new List<IntPtr>();
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h) && Class(h) == name) found.Add(h);
      return true;
    }, IntPtr.Zero);
    return found;
  }
  // A dialog's button pressed (BM_CLICK).
  public static bool Click(IntPtr d, int id) {
    var b = GetDlgItem(d, id); if (b == IntPtr.Zero) return false;
    SendMessage(b, 0x00F5, IntPtr.Zero, IntPtr.Zero); return true;
  }
  // The Alt key lets a process that is not in front bring a window there.
  public static bool Front(IntPtr h) {
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
    SetForegroundWindow(h);
    return GetForegroundWindow() == h;
  }
}
"@

# Waits for the end of the C++ client's process $p, at most $limitSeconds; false when it has not
# ended by then.
function Wait-CppRun($p, [string]$name, [int]$limitSeconds) {
    $fronted = $false
    for ($t = 1; $t -le $limitSeconds; $t++) {
        if ($p.WaitForExit(1000)) { return $true }
        # 6 is the Yes button.
        foreach ($d in [CppWindow]::Of([uint32]$p.Id, '#32770')) {
            Write-Host "$name t=$t s: dialog, Yes pressed: $([CppWindow]::Click($d, 6))"
        }
        if (-not $fronted) {
            $main = [CppWindow]::Of([uint32]$p.Id, 'OutpostFrontier') | Select-Object -First 1
            if ($main) { $fronted = $true; Write-Host "$name t=$t s: foreground $([CppWindow]::Front($main))" }
        }
    }
    return $false
}
