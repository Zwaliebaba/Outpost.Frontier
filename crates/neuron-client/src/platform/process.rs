//! The client process's memory (`GetProcessMemoryInfo`, `HeapSummary`), for the oracle
//! run's port-only memory record (P6.6, decision O65 (4);
//! `game_app::oracle::memory`).

use windows::Win32::System::Memory::{GetProcessHeap, HEAP_SUMMARY, HeapSummary};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;

/// The process's working set and private bytes, in bytes; `None` when the
/// system cannot say.
#[must_use]
pub fn memory_counters() -> Option<(u64, u64)> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the current process's pseudo handle, and an out structure of
    // the extended form whose size `cb` gives; the call reads it through the
    // basic form's pointer, as the API documents.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    }
    .ok()?;
    Some((
        u64::try_from(counters.WorkingSetSize).ok()?,
        u64::try_from(counters.PrivateUsage).ok()?,
    ))
}

/// The process heap, from which every Rust allocation comes, in bytes:
/// what is allocated in it, and what the system holds for it. What the
/// process has beside the heap is the graphics driver's and the system's.
/// `None` when the system cannot say.
#[must_use]
pub fn heap_counters() -> Option<(u64, u64)> {
    let mut summary = HEAP_SUMMARY {
        cb: size_of::<HEAP_SUMMARY>() as u32,
        ..Default::default()
    };
    // SAFETY: the process heap's handle, valid for the process's life, and
    // an out structure whose size `cb` gives.
    unsafe {
        let heap = GetProcessHeap().ok()?;
        HeapSummary(heap, 0, &raw mut summary).ok().ok()?;
    }
    Some((
        u64::try_from(summary.cbAllocated).ok()?,
        u64::try_from(summary.cbCommitted).ok()?,
    ))
}
