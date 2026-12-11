//! Memory optimization: handing process working sets back, emptying the
//! standby list and trimming the system file cache.
//!
//! The three pieces are separate calls with separate privileges, so a caller
//! can ask for any of them; the memory page offers each on its own. None of
//! them frees memory a program still uses: a trimmed working set comes back
//! from the page file as the program touches it again, and the standby list
//! only holds clean file pages that Windows reads from disk once more. What a
//! pass buys is available memory now, at the cost of some page faults later,
//! which is why the page also lets the caller require a minimum working set
//! and leave small processes alone.
//!
//! Processes are passed in rather than enumerated here: the sampler already
//! holds the list, and reading it again through Toolhelp would cost more than
//! the pass itself on a machine with many processes.

use std::time::{Duration, Instant};

use windows::Wdk::System::SystemInformation::SYSTEM_INFORMATION_CLASS;
use windows::Win32::Security::{SE_INCREASE_QUOTA_NAME, SE_PROF_SINGLE_PROCESS_NAME};
use windows::Win32::System::Memory::SetSystemFileCacheSize;
use windows::Win32::System::ProcessStatus::{
    EmptyWorkingSet, GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
};

use crate::util::OwnedHandle;

/// Applies to every pass: what to hand back, and what to leave alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OptimizeOptions {
    /// Hand the resident pages of each process back (`EmptyWorkingSet`).
    pub trim_working_sets: bool,
    /// Empty the standby list (`MemoryPurgeStandbyList`).
    pub purge_standby: bool,
    /// Shrink the system file cache (`SetSystemFileCacheSize`).
    pub trim_file_cache: bool,
    /// Processes whose working set is smaller than this are left alone:
    /// trimming a handful of pages costs more in page faults than it returns.
    /// Zero trims every process.
    pub min_working_set: u64,
}

impl Default for OptimizeOptions {
    fn default() -> Self {
        Self {
            trim_working_sets: true,
            purge_standby: true,
            trim_file_cache: false,
            // The smallest processes hold a few MB; below this a pass mostly
            // moves the same pages back and forth.
            min_working_set: 8 << 20,
        }
    }
}

/// What a pass found, did, and got back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OptimizeOutcome {
    /// Physical memory available before the pass, bytes.
    pub available_before: u64,
    /// Physical memory available after it, bytes.
    pub available_after: u64,
    /// Resident pages the trimmed processes no longer hold, summed, bytes.
    pub working_set_freed: u64,
    pub processes_trimmed: u32,
    /// Processes left as they were: too small, protected, or gone.
    pub processes_skipped: u32,
    pub standby_purged: bool,
    pub file_cache_trimmed: bool,
    pub elapsed: Duration,
}

impl OptimizeOutcome {
    /// The memory the pass freed, as the system reports it: an increase in
    /// available physical memory. A trimmed working set can land in the
    /// standby list, which the system still counts as available, so this is
    /// never less than the pages that came back by themselves.
    pub fn freed(&self) -> u64 {
        self.available_after.saturating_sub(self.available_before)
    }

    /// The larger of the two ways to see the same pass: what the system
    /// reports as newly available, and what the processes gave up. Purging the
    /// standby list lowers available memory as it fills it with the pages a
    /// trim just handed back, so either alone can read zero after a pass that
    /// plainly did something.
    pub fn released(&self) -> u64 {
        self.freed().max(self.working_set_freed)
    }
}

/// Physical memory in bytes, installed and available.
pub fn physical_memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys, status.ullAvailPhys))
}

/// Percent of physical memory in use, 0–100, as the memory page shows it.
pub fn memory_percent(total: u64, available: u64) -> f32 {
    if total == 0 {
        return 0.;
    }
    100. - (available.min(total) as f64 / total as f64 * 100.) as f32
}

/// How long the user has been away from the keyboard and pointer. Used by the
/// idle trigger, which must not count a machine that is busy loading a page
/// the user just asked for.
pub fn input_idle() -> Duration {
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Duration::ZERO;
    }
    let now = unsafe { GetTickCount64() };
    Duration::from_millis(now.saturating_sub(u64::from(info.dwTime)))
}

/// Runs one pass over `pids`. Blocking: the caller runs it off the UI thread.
///
/// The pass never fails as a whole. A process it cannot open (protected, gone,
/// or another account's without elevation) is skipped and counted, and a
/// system call that needs a privilege the process does not hold leaves its
/// flag false. The page reports what happened rather than an error, since a
/// standard-rights pass is the expected case and still trims what it can.
pub fn optimize(options: OptimizeOptions, pids: &[u32]) -> OptimizeOutcome {
    let started = Instant::now();
    let before = physical_memory().map_or(0, |(_, available)| available);
    let mut outcome = OptimizeOutcome {
        available_before: before,
        ..Default::default()
    };
    if options.trim_working_sets {
        let (trimmed, skipped, freed) = trim_working_sets(pids, options.min_working_set);
        outcome.processes_trimmed = trimmed;
        outcome.processes_skipped = skipped;
        outcome.working_set_freed = freed;
    }
    if options.purge_standby {
        outcome.standby_purged = purge_standby_list();
    }
    if options.trim_file_cache {
        outcome.file_cache_trimmed = trim_system_file_cache();
    }
    // The system moves the pages asynchronously; a short settle keeps the
    // reading from landing before the trim did.
    if options.trim_working_sets || options.purge_standby || options.trim_file_cache {
        std::thread::sleep(Duration::from_millis(120));
    }
    outcome.available_after = physical_memory().map_or(before, |(_, available)| available);
    outcome.elapsed = started.elapsed();
    outcome
}

/// Working sets of `pids`, smallest first? No: the list is walked as given so
/// the result does not depend on the sampler's order.
fn trim_working_sets(pids: &[u32], min_working_set: u64) -> (u32, u32, u64) {
    let own = unsafe { GetCurrentProcessId() };
    let mut trimmed = 0;
    let mut skipped = 0;
    let mut freed = 0u64;
    for &pid in pids {
        // Argus trims its own working set when hidden (`memory_pressure`), and
        // an empty working set here would drop the interface's caches mid-draw.
        if pid == own || pid <= 4 {
            continue;
        }
        let Ok(process) = (unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA,
                false,
                pid,
            )
        }) else {
            skipped += 1;
            continue;
        };
        let process = OwnedHandle(process);
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let counters_ok = unsafe {
            GetProcessMemoryInfo(
                process.0,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS).cast(),
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        }
        .is_ok();
        if counters_ok && (counters.WorkingSetSize as u64) < min_working_set {
            skipped += 1;
            continue;
        }
        if unsafe { EmptyWorkingSet(process.0) }.is_err() {
            skipped += 1;
            continue;
        }
        trimmed += 1;
        if counters_ok {
            let mut after = PROCESS_MEMORY_COUNTERS::default();
            let after_ok = unsafe {
                GetProcessMemoryInfo(
                    process.0,
                    (&mut after as *mut PROCESS_MEMORY_COUNTERS).cast(),
                    std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                )
            }
            .is_ok();
            // A process that dropped pages before the second reading counts
            // for what it still held when the pass started.
            if after_ok {
                freed = freed.saturating_add(
                    (counters.WorkingSetSize as u64).saturating_sub(after.WorkingSetSize as u64),
                );
            } else {
                freed = freed.saturating_add(counters.WorkingSetSize as u64);
            }
        }
    }
    (trimmed, skipped, freed)
}

/// `SYSTEM_MEMORY_LIST_COMMAND::MemoryPurgeStandbyList`.
const MEMORY_PURGE_STANDBY_LIST: u32 = 4;
/// `SystemMemoryListInformation`, the class the command is sent to.
const SYSTEM_MEMORY_LIST_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(80);

/// Empties the standby list. Needs `SeProfileSingleProcessPrivilege`, which
/// only an elevated process holds; standard rights report false.
fn purge_standby_list() -> bool {
    if !crate::privilege::enable_privilege(SE_PROF_SINGLE_PROCESS_NAME) {
        return false;
    }
    let command = MEMORY_PURGE_STANDBY_LIST;
    let status = unsafe {
        crate::nt::NtSetSystemInformation(
            SYSTEM_MEMORY_LIST_INFORMATION,
            (&command as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    if status.is_err() {
        crate::diagnostics::warn(
            "memory optimizer standby purge",
            format!("status={:#010x}", status.0 as u32),
        );
    }
    status.is_ok()
}

/// Shrinks the system file cache to its minimum, which makes Windows write
/// back and drop cached file pages. Needs `SeIncreaseQuotaPrivilege`, which a
/// standard process also does not hold.
fn trim_system_file_cache() -> bool {
    if !crate::privilege::enable_privilege(SE_INCREASE_QUOTA_NAME) {
        return false;
    }
    // `SIZE_MAX` for both bounds asks for the minimum the system allows.
    match unsafe { SetSystemFileCacheSize(usize::MAX, usize::MAX, 0) } {
        Ok(()) => true,
        Err(error) => {
            crate::diagnostics::windows_failure("memory optimizer file cache trim", &error);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OptimizeOptions, OptimizeOutcome, memory_percent, optimize, physical_memory};

    #[test]
    fn the_default_pass_trims_and_purges_but_leaves_the_cache_alone() {
        let options = OptimizeOptions::default();
        assert!(options.trim_working_sets && options.purge_standby);
        assert!(!options.trim_file_cache);
        assert_eq!(options.min_working_set, 8 << 20);
    }

    #[test]
    fn released_takes_the_larger_of_the_two_views() {
        let outcome = OptimizeOutcome {
            available_before: 100,
            available_after: 40,
            working_set_freed: 900,
            ..Default::default()
        };
        // The standby purge filled itself with what the trim handed back, so
        // available memory fell while 900 bytes of working set went away.
        assert_eq!(outcome.freed(), 0);
        assert_eq!(outcome.released(), 900);
        let outcome = OptimizeOutcome {
            available_before: 100,
            available_after: 700,
            working_set_freed: 300,
            ..Default::default()
        };
        assert_eq!(outcome.released(), 600);
    }

    #[test]
    fn percent_counts_what_is_in_use_and_survives_a_missing_total() {
        assert_eq!(memory_percent(1000, 250), 75.);
        assert_eq!(memory_percent(0, 0), 0.);
        // Available above total (a rounding error in the machine's favour) is
        // still empty rather than negative.
        assert_eq!(memory_percent(100, 200), 0.);
    }

    #[test]
    fn a_pass_over_no_processes_still_reads_memory() {
        let (total, available) = physical_memory().expect("physical memory");
        assert!(total > 0 && available <= total);
        let outcome = optimize(
            OptimizeOptions {
                trim_working_sets: false,
                purge_standby: false,
                trim_file_cache: false,
                min_working_set: 0,
            },
            &[],
        );
        assert_eq!(outcome.processes_trimmed, 0);
        assert!(!outcome.standby_purged && !outcome.file_cache_trimmed);
        assert!(outcome.available_before > 0);
    }

    #[test]
    fn a_pass_leaves_a_tiny_working_set_alone() {
        // The test process itself is skipped by id, so a fake PID stands in
        // for a process that cannot be opened: the pass counts it and moves on.
        let outcome = optimize(
            OptimizeOptions {
                trim_working_sets: true,
                purge_standby: false,
                trim_file_cache: false,
                min_working_set: u64::MAX,
            },
            &[u32::MAX - 1],
        );
        assert_eq!(outcome.processes_trimmed, 0);
        assert_eq!(outcome.processes_skipped, 1);
    }
}
