//! A process's memory (`GetProcessMemoryInfo`): the client's own (with its
//! heap's, `HeapSummary`), for the oracle run's port-only memory record
//! (P6.6, decision O65 (4); `game_app::oracle::memory`), and a server's, for
//! the load run that started it (P6.2, `apps/outpost-server/tests/load.rs`).

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{GetProcessHeap, HEAP_SUMMARY, HeapSummary};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::Owned;

/// The process's working set and private bytes, in bytes; `None` when the
/// system cannot say.
#[must_use]
pub fn memory_counters() -> Option<(u64, u64)> {
    // SAFETY: the call takes nothing and answers a pseudo handle that needs
    // no closing.
    counters_of(unsafe { GetCurrentProcess() })
}

/// [`memory_counters`] of the process with the id `id`; `None` too when it
/// is gone or not ours to ask.
#[must_use]
pub fn memory_counters_of(id: u32) -> Option<(u64, u64)> {
    // SAFETY: the call reads its values alone; the handle it answers is
    // owned here and closed once.
    let process =
        unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?) };
    counters_of(*process)
}

fn counters_of(process: HANDLE) -> Option<(u64, u64)> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: an open process's handle or the current one's pseudo handle,
    // and an out structure of the extended form whose size `cb` gives; the
    // call reads it through the basic form's pointer, as the API documents.
    unsafe {
        GetProcessMemoryInfo(
            process,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The id's figures are the process's own.
    #[test]
    fn a_process_is_found_by_its_id() {
        let (set, private) = memory_counters().expect("its own");
        let (other_set, other_private) = memory_counters_of(std::process::id()).expect("by its id");
        assert!(set > 0 && private > 0);
        assert!(other_set.abs_diff(set) < set && other_private.abs_diff(private) < private);
        assert_eq!(memory_counters_of(0), None);
    }
}
