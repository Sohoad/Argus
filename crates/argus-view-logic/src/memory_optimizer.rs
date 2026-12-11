//! The memory optimizer's settings and when it runs by itself.
//!
//! Three triggers can each run a pass: a memory threshold the machine reaches,
//! a fixed interval since the last pass, and a stretch of idle time with the
//! processor quiet. They are separate choices because they answer different
//! situations — a threshold catches a heavy program, the interval slowly hands
//! back pages a long session accumulated, and the idle trigger works while
//! nobody watches, when the page faults a trim causes cost nothing.
//!
//! The policy is here, away from the Windows calls it leads to: it is plain
//! arithmetic on a reading, and its tests run without a machine in any
//! particular state.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::prefs::Prefs;

/// The prefix every setting of the page is saved under.
pub const PREFIX: &str = "memoryOptimizer.";
/// Whether passes run by themselves.
pub const AUTO: &str = "memoryOptimizer.auto";
/// The share of physical memory in use that starts a pass, percent.
pub const THRESHOLD: &str = "memoryOptimizer.thresholdPercent";
/// Minutes between passes the interval trigger starts.
pub const INTERVAL: &str = "memoryOptimizer.intervalMinutes";
/// Minutes without input the idle trigger waits for.
pub const IDLE: &str = "memoryOptimizer.idleMinutes";
/// Processor usage under which the machine counts as idle, percent.
pub const IDLE_CPU: &str = "memoryOptimizer.idleCpuPercent";
/// Hand process working sets back.
pub const TRIM_WORKING_SETS: &str = "memoryOptimizer.trimWorkingSets";
/// Empty the standby list.
pub const PURGE_STANDBY: &str = "memoryOptimizer.purgeStandby";
/// Shrink the system file cache.
pub const TRIM_FILE_CACHE: &str = "memoryOptimizer.trimFileCache";
/// Empty every standby page, not just the low-priority ones.
pub const DEEP_STANDBY: &str = "memoryOptimizer.deepStandby";
/// Leave programs with a window on screen alone.
pub const SKIP_ACTIVE: &str = "memoryOptimizer.skipActive";
/// The smallest working set a pass trims, MB.
pub const MIN_WORKING_SET: &str = "memoryOptimizer.minWorkingSetMb";

/// The shortest time between two passes, whatever asked for them: a pass
/// hands pages back to programs that fault them in again, so running it twice
/// in a row only costs the faults.
pub const MIN_GAP: Duration = Duration::from_secs(60);

/// The shortest gap the idle trigger keeps, on top of `MIN_GAP`: it exists to
/// work while the machine is quiet, not right after another pass.
pub const IDLE_MIN_GAP: Duration = Duration::from_secs(300);

/// The memory thresholds the page offers, `0` for off.
pub const THRESHOLD_CHOICES: [u8; 5] = [0, 70, 80, 85, 90];
/// The intervals the page offers, in minutes, `0` for off.
pub const INTERVAL_CHOICES: [u16; 5] = [0, 15, 30, 60, 120];
/// The idle stretches the page offers, in minutes, `0` for off.
pub const IDLE_CHOICES: [u16; 5] = [0, 5, 15, 30, 60];
/// Processor usage below which the machine counts as idle, percent.
pub const IDLE_CPU_CEILINGS: [u8; 4] = [5, 10, 20, 30];

/// What a pass does, and when one may run by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemoryOptimizerSettings {
    /// Run passes by themselves. Off, the triggers below do nothing and only
    /// the button on the page runs a pass.
    pub auto_enabled: bool,
    /// Run a pass once this share of physical memory is in use, percent; `0`
    /// turns the trigger off.
    pub threshold_percent: u8,
    /// Run a pass this many minutes after the last one; `0` turns it off.
    pub interval_minutes: u16,
    /// Run a pass after this many minutes without input while the processor
    /// is quiet; `0` turns it off.
    pub idle_minutes: u16,
    /// The processor usage under which the machine counts as idle, percent.
    pub idle_cpu_percent: u8,
    /// Hand each process's resident pages back.
    pub trim_working_sets: bool,
    /// Empty the standby list.
    pub purge_standby: bool,
    /// Shrink the system file cache.
    pub trim_file_cache: bool,
    /// Empty every standby page, not just the low-priority ones Windows would
    /// drop first. Deep purges also throw away the file cache programs are
    /// about to read, so the default is the shallow one.
    pub deep_standby: bool,
    /// Leave programs with a window on screen alone: they fault a trimmed
    /// page back at once, so trimming them costs more than it returns.
    pub skip_active: bool,
    /// Leave processes holding less than this alone, MB.
    pub min_working_set_mb: u16,
}

impl Default for MemoryOptimizerSettings {
    fn default() -> Self {
        Self {
            // Opt-in: a task manager that handed every program's pages back on
            // its own from the first start would make the machine slower, not
            // faster, so a pass only runs when someone asks.
            auto_enabled: false,
            threshold_percent: 85,
            interval_minutes: 0,
            idle_minutes: 0,
            idle_cpu_percent: 10,
            trim_working_sets: true,
            purge_standby: true,
            // Off by default: it also drops the file cache Explorer and
            // programs read through, which makes the next launch slower.
            trim_file_cache: false,
            deep_standby: false,
            skip_active: true,
            // Programs below this hold too little to be worth the faults.
            min_working_set_mb: 32,
        }
    }
}

impl MemoryOptimizerSettings {
    /// Reads the settings a choice at a time, so a value the page never saved
    /// follows the default and a single choice can be saved on its own.
    pub fn load(prefs: &Prefs) -> Self {
        let default = Self::default();
        Self {
            auto_enabled: prefs.get(AUTO, default.auto_enabled),
            threshold_percent: prefs.get(THRESHOLD, default.threshold_percent),
            interval_minutes: prefs.get(INTERVAL, default.interval_minutes),
            idle_minutes: prefs.get(IDLE, default.idle_minutes),
            idle_cpu_percent: prefs.get(IDLE_CPU, default.idle_cpu_percent),
            trim_working_sets: prefs.get(TRIM_WORKING_SETS, default.trim_working_sets),
            purge_standby: prefs.get(PURGE_STANDBY, default.purge_standby),
            trim_file_cache: prefs.get(TRIM_FILE_CACHE, default.trim_file_cache),
            deep_standby: prefs.get(DEEP_STANDBY, default.deep_standby),
            skip_active: prefs.get(SKIP_ACTIVE, default.skip_active),
            min_working_set_mb: prefs.get(MIN_WORKING_SET, default.min_working_set_mb),
        }
        .sanitized()
    }

    /// Saves every setting: for a reset to the defaults, which the page's
    /// controls otherwise write one at a time as they are chosen.
    pub fn save(&self, prefs: &mut Prefs) {
        let settings = self.sanitized();
        prefs.set(AUTO, settings.auto_enabled);
        prefs.set(THRESHOLD, settings.threshold_percent);
        prefs.set(INTERVAL, settings.interval_minutes);
        prefs.set(IDLE, settings.idle_minutes);
        prefs.set(IDLE_CPU, settings.idle_cpu_percent);
        prefs.set(TRIM_WORKING_SETS, settings.trim_working_sets);
        prefs.set(PURGE_STANDBY, settings.purge_standby);
        prefs.set(TRIM_FILE_CACHE, settings.trim_file_cache);
        prefs.set(DEEP_STANDBY, settings.deep_standby);
        prefs.set(SKIP_ACTIVE, settings.skip_active);
        prefs.set(MIN_WORKING_SET, settings.min_working_set_mb);
    }

    /// Keeps saved values inside what the page offers, so a hand-edited file
    /// or a value from a later version cannot ask for a pass every second.
    pub fn sanitized(mut self) -> Self {
        let snap = |value: u8, choices: &[u8], fallback: u8| {
            choices
                .iter()
                .copied()
                .min_by_key(|choice| choice.abs_diff(value))
                .unwrap_or(fallback)
        };
        self.threshold_percent = snap(self.threshold_percent, &THRESHOLD_CHOICES, 85);
        self.idle_cpu_percent = snap(self.idle_cpu_percent, &IDLE_CPU_CEILINGS, 10);
        self.interval_minutes = INTERVAL_CHOICES
            .iter()
            .copied()
            .min_by_key(|choice| choice.abs_diff(self.interval_minutes))
            .unwrap_or(0);
        self.idle_minutes = IDLE_CHOICES
            .iter()
            .copied()
            .min_by_key(|choice| choice.abs_diff(self.idle_minutes))
            .unwrap_or(0);
        self.min_working_set_mb = self.min_working_set_mb.min(1024);
        self
    }

    /// The smallest working set a pass trims, bytes. Kept here rather than as
    /// the native option so this module stays platform-free.
    pub fn min_working_set(&self) -> u64 {
        u64::from(self.min_working_set_mb) << 20
    }
}

/// What the machine looked like when the triggers were last checked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Physical memory in use, percent.
    pub used_percent: f32,
    /// Processor usage, percent.
    pub cpu_percent: f32,
    /// How long the processor has stayed at or below the idle ceiling, as
    /// sampled by the caller. The idle trigger counts this rather than input
    /// silence: a machine can sit untouched while a download, a build or an
    /// indexer keeps every core busy, and a pass then is the last thing it
    /// needs.
    pub cpu_quiet_for: Duration,
    /// How long since the last pass, by the button or by a trigger.
    pub since_last: Duration,
    /// A pass is already running: nothing may start another.
    pub running: bool,
}

/// Which trigger asked for the pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Memory in use reached the threshold.
    Threshold,
    /// The interval since the last pass went by.
    Interval,
    /// The machine sat idle with the processor quiet.
    Idle,
}

impl Trigger {
    pub const fn as_str(self) -> &'static str {
        match self {
            Trigger::Threshold => "threshold",
            Trigger::Interval => "interval",
            Trigger::Idle => "idle",
        }
    }
}

/// Whether a pass may run now, and which trigger asked for it.
///
/// The threshold wins: when memory is nearly gone the other two would run the
/// same pass anyway, and the reason shown to the user should be the one that
/// mattered. Idle time comes before the interval — it only fires while the
/// processor is quiet, so it is the one pass that costs nothing — and the
/// interval is the fallback for a machine that never goes quiet.
pub fn trigger(settings: &MemoryOptimizerSettings, reading: &Reading) -> Option<Trigger> {
    if !settings.auto_enabled || reading.running || reading.since_last < MIN_GAP {
        return None;
    }
    if settings.threshold_percent > 0
        && reading.used_percent >= f32::from(settings.threshold_percent)
    {
        return Some(Trigger::Threshold);
    }
    if settings.idle_minutes > 0
        && reading.since_last >= IDLE_MIN_GAP
        && reading.cpu_quiet_for >= Duration::from_secs(u64::from(settings.idle_minutes) * 60)
        && reading.cpu_percent <= f32::from(settings.idle_cpu_percent)
    {
        return Some(Trigger::Idle);
    }
    if settings.interval_minutes > 0
        && reading.since_last >= Duration::from_secs(u64::from(settings.interval_minutes) * 60)
    {
        return Some(Trigger::Interval);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{IDLE_MIN_GAP, MemoryOptimizerSettings, Reading, Trigger, trigger};
    use std::time::Duration;

    fn reading(used: f32, cpu: f32, quiet: u64, since_last: u64) -> Reading {
        Reading {
            used_percent: used,
            cpu_percent: cpu,
            cpu_quiet_for: Duration::from_secs(quiet),
            since_last: Duration::from_secs(since_last),
            running: false,
        }
    }

    fn enabled() -> MemoryOptimizerSettings {
        MemoryOptimizerSettings {
            auto_enabled: true,
            threshold_percent: 85,
            interval_minutes: 30,
            idle_minutes: 15,
            idle_cpu_percent: 10,
            ..Default::default()
        }
    }

    #[test]
    fn nothing_runs_by_itself_until_it_is_turned_on() {
        let mut settings = enabled();
        settings.auto_enabled = false;
        assert_eq!(trigger(&settings, &reading(99., 0., 9_999, 9_999)), None);
    }

    #[test]
    fn a_pass_never_follows_another_within_a_minute() {
        let settings = enabled();
        assert_eq!(trigger(&settings, &reading(99., 0., 9_999, 0)), None);
        assert_eq!(trigger(&settings, &reading(99., 0., 9_999, 59)), None);
        assert_eq!(
            trigger(&settings, &reading(99., 0., 9_999, 60)),
            Some(Trigger::Threshold)
        );
    }

    #[test]
    fn a_running_pass_holds_the_others_back() {
        let settings = enabled();
        let mut busy = reading(99., 0., 9_999, 9_999);
        busy.running = true;
        assert_eq!(trigger(&settings, &busy), None);
    }

    #[test]
    fn the_threshold_wins_and_idle_time_comes_before_the_interval() {
        let settings = enabled();
        // All three conditions hold at once.
        assert_eq!(
            trigger(&settings, &reading(90., 1., 3_600, 3_600)),
            Some(Trigger::Threshold)
        );
        // Below the threshold, a quiet processor decides before the interval:
        // the pass costs nothing while nothing is running.
        assert_eq!(
            trigger(&settings, &reading(50., 1., 3_600, 3_600)),
            Some(Trigger::Idle)
        );
        // A busy processor leaves the interval to run the pass.
        assert_eq!(
            trigger(&settings, &reading(50., 45., 0, 3_600)),
            Some(Trigger::Interval)
        );
    }

    #[test]
    fn idle_time_needs_a_quiet_processor_and_a_long_enough_gap() {
        let mut settings = enabled();
        settings.interval_minutes = 0;
        // The processor is busy: a long silence in input does not count.
        assert_eq!(trigger(&settings, &reading(50., 45., 3_600, 3_600)), None);
        // Not away long enough.
        assert_eq!(trigger(&settings, &reading(50., 1., 600, 3_600)), None);
        // Away long enough, but the last pass was too recent for the trigger.
        let since = IDLE_MIN_GAP.as_secs() - 1;
        assert_eq!(trigger(&settings, &reading(50., 1., 3_600, since)), None);
    }

    #[test]
    fn every_trigger_can_be_turned_off_on_its_own() {
        let mut settings = enabled();
        settings.threshold_percent = 0;
        settings.interval_minutes = 0;
        settings.idle_minutes = 0;
        assert_eq!(trigger(&settings, &reading(99., 0., 9_999, 9_999)), None);
    }

    #[test]
    fn saved_values_outside_the_choices_snap_to_the_nearest() {
        let settings = MemoryOptimizerSettings {
            threshold_percent: 87,
            interval_minutes: 47,
            idle_minutes: 1,
            idle_cpu_percent: 12,
            min_working_set_mb: 9_999,
            ..Default::default()
        }
        .sanitized();
        assert_eq!(settings.threshold_percent, 85);
        assert_eq!(settings.interval_minutes, 60);
        assert_eq!(settings.idle_minutes, 0);
        assert_eq!(settings.idle_cpu_percent, 10);
        assert_eq!(settings.min_working_set_mb, 1024);
    }

    #[test]
    fn a_pass_leaves_small_processes_alone_by_default() {
        let settings = MemoryOptimizerSettings::default();
        assert_eq!(settings.min_working_set(), 32 << 20);
        assert!(settings.trim_working_sets && settings.purge_standby);
        assert!(!settings.trim_file_cache);
        assert!(!settings.deep_standby && settings.skip_active);
        assert!(!settings.auto_enabled);
    }
}
