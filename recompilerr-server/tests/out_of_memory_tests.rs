//! Builds that lose a process for lack of memory. `tests/isolation` checks it with a real limit.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};

use recompilerr_server::engine::builder::out_of_memory::{
    is_out_of_memory_stall, out_of_memory_warning,
};
use recompilerr_server::engine::builder::output_level::output_level;
use recompilerr_server::engine::worker::memory_watch::{
    MemoryAction, MemoryWatch, DEFAULT_STALL_WINDOW,
};
use recompilerr_server::engine::worker::supervisor::{job_error, JobEnd};
use recompilerr_server::util::memory_usage::{
    effective_memory_limit, parse_meminfo_total, parse_memory_events_oom_kill, parse_memory_max,
};

const GIB: u64 = 1024 * 1024 * 1024;
const WINDOW: Duration = Duration::from_secs(600);
const IDLE: Option<f32> = Some(0.003);

/// A watch with a clock that the test moves.
struct Lab {
    watch: MemoryWatch,
    now: Instant,
}

impl Lab {
    fn new(oom_kills: Option<u64>) -> Self {
        let now = Instant::now();
        Self { watch: MemoryWatch::new(oom_kills, WINDOW, now), now }
    }

    fn after(&mut self, secs: u64, oom_kills: Option<u64>, cpu: Option<f32>) -> MemoryAction {
        self.now += Duration::from_secs(secs);
        self.watch.check(oom_kills, cpu, self.now)
    }

    /// Checks every 2 s, as the worker does, with the CPU use of each second since the start. Returns
    /// when the build is stopped, if it is before `limit`.
    fn stopped_after(&mut self, limit: u64, cpu_at: impl Fn(u64) -> f32) -> Option<u64> {
        (2..=limit)
            .step_by(2)
            .find(|secs| self.after(2, Some(1), Some(cpu_at(*secs))) == MemoryAction::Stop)
    }

    fn event_after(&mut self, secs: u64) {
        self.now += Duration::from_secs(secs);
        self.watch.saw_event(self.now);
    }
}

#[test]
fn the_cgroup_files_are_read() {
    let events = "low 0\nhigh 0\nmax 20299\noom 1\noom_kill 3\noom_group_kill 0\n";
    assert_eq!(parse_memory_events_oom_kill(events), Some(3));
    assert_eq!(parse_memory_events_oom_kill("oom 1\noom_group_kill 2\n"), None);
    assert_eq!(parse_memory_events_oom_kill("oom_kill many\n"), None);
    assert_eq!(parse_memory_events_oom_kill(""), None);

    assert_eq!(parse_memory_max("12884901888\n"), Some(12 * GIB));
    assert_eq!(parse_memory_max("max\n"), None);

    let meminfo = "MemTotal:       16384 kB\nMemFree:         1024 kB\n";
    assert_eq!(parse_meminfo_total(meminfo), Some(16384 * 1024));
    assert_eq!(parse_meminfo_total("MemFree: 1024 kB\n"), None);
}

#[test]
fn the_limit_is_never_more_than_the_ram_of_the_host() {
    assert_eq!(effective_memory_limit(Some(12 * GIB), Some(15 * GIB)), Some(12 * GIB));
    assert_eq!(effective_memory_limit(Some(64 * GIB), Some(15 * GIB)), Some(15 * GIB));
    assert_eq!(effective_memory_limit(None, Some(15 * GIB)), Some(15 * GIB));
    assert_eq!(effective_memory_limit(Some(12 * GIB), None), Some(12 * GIB));
    assert_eq!(effective_memory_limit(None, None), None);
}

#[test]
fn a_silent_build_that_lost_nothing_is_never_stopped() {
    // The kills of an earlier job do not count
    let mut lab = Lab::new(Some(4));
    for _ in 0..100 {
        assert_eq!(lab.after(60, Some(4), IDLE), MemoryAction::Nothing);
    }
    assert_eq!(lab.watch.finish(Some(4)), None);
}

#[test]
fn a_build_that_does_not_move_after_a_kill_is_stopped() {
    let mut lab = Lab::new(Some(4));
    // The silence before the kill does not count
    lab.after(3000, Some(4), IDLE);
    assert_eq!(lab.after(2, Some(5), IDLE), MemoryAction::Warn(1));
    assert_eq!(lab.after(598, Some(5), IDLE), MemoryAction::Nothing);
    assert_eq!(lab.after(2, Some(5), IDLE), MemoryAction::Stop);
}

#[test]
fn output_cpu_use_and_new_kills_start_the_window_again() {
    let mut lab = Lab::new(Some(0));
    lab.after(2, Some(1), IDLE);
    lab.event_after(500);
    assert_eq!(lab.after(500, Some(1), IDLE), MemoryAction::Nothing);
    // A long link is silent, but it works
    assert_eq!(lab.after(50, Some(1), Some(0.9)), MemoryAction::Nothing);
    assert_eq!(lab.after(500, Some(1), IDLE), MemoryAction::Nothing);
    assert_eq!(lab.after(50, Some(2), IDLE), MemoryAction::Warn(2));
    assert_eq!(lab.after(599, Some(2), IDLE), MemoryAction::Nothing);
    assert_eq!(lab.after(1, Some(2), IDLE), MemoryAction::Stop);
}

#[test]
fn short_bursts_of_an_idle_build_do_not_keep_it_alive() {
    let burst = |secs: u64| if secs % 300 == 0 { 0.5 } else { 0.003 };
    let stopped = Lab::new(Some(0)).stopped_after(7200, burst);
    assert!(stopped.is_some_and(|secs| (600..=660).contains(&secs)), "{:?}", stopped);
}

#[test]
fn a_build_that_works_is_never_stopped() {
    for cores in [0.1, 1.0, 4.0] {
        assert_eq!(Lab::new(Some(0)).stopped_after(7200, |_| cores), None, "{cores} cores");
    }
    // Work that waits for the disk half of the time
    let uneven = |secs: u64| if secs % 4 == 0 { 0.2 } else { 0.0 };
    assert_eq!(Lab::new(Some(0)).stopped_after(7200, uneven), None);
}

#[test]
fn work_after_an_idle_time_starts_the_window_again() {
    // It works between 580 s and 700 s
    let cpu = |secs: u64| if (580..=700).contains(&secs) { 1.0 } else { 0.003 };
    let stopped = Lab::new(Some(0)).stopped_after(7200, cpu);
    // Without a delay for the work that is still in the average
    assert_eq!(stopped, Some(1300));
}

#[test]
fn a_short_window_has_a_short_average() {
    let new = || {
        let now = Instant::now();
        Lab { watch: MemoryWatch::new(Some(0), Duration::from_secs(6), now), now }
    };
    assert_eq!(new().stopped_after(60, |secs| if secs <= 4 { 1.0 } else { 0.003 }), Some(10));
    assert_eq!(new().stopped_after(600, |_| 0.1), None);
}

#[test]
fn without_a_known_cpu_use_the_build_is_not_stopped() {
    let mut lab = Lab::new(Some(0));
    assert_eq!(lab.after(2, Some(1), None), MemoryAction::Warn(1));
    for _ in 0..100 {
        assert_eq!(lab.after(60, Some(1), None), MemoryAction::Nothing);
    }
}

#[test]
fn without_the_counter_nothing_is_watched() {
    let mut lab = Lab::new(None);
    assert_eq!(lab.after(2, Some(9), IDLE), MemoryAction::Nothing);
    assert_eq!(lab.after(5000, None, IDLE), MemoryAction::Nothing);
    assert_eq!(lab.watch.finish(Some(9)), None);
}

#[test]
fn many_kills_give_few_warnings() {
    let mut lab = Lab::new(Some(0));
    let actions: Vec<_> = (1..=200).map(|kills| lab.after(2, Some(kills), Some(3.0))).collect();
    let warnings: Vec<_> = actions.into_iter().filter(|a| *a != MemoryAction::Nothing).collect();
    assert_eq!(warnings, [MemoryAction::Warn(1), MemoryAction::Warn(151)]);
}

#[test]
fn a_kill_just_before_the_end_is_noticed_once() {
    let mut lab = Lab::new(Some(4));
    lab.after(2, Some(4), IDLE);
    assert_eq!(lab.watch.finish(Some(5)), Some(1));
    assert!(lab.watch.has_kills());

    let mut warned = Lab::new(Some(4));
    warned.after(2, Some(5), IDLE);
    assert_eq!(warned.watch.finish(Some(5)), None);
    assert!(warned.watch.has_kills());
}

#[test]
fn an_invalid_window_is_the_default_one() {
    for value in [None, Some(""), Some("0"), Some("-5"), Some("ten"), Some("1.5")] {
        assert_eq!(MemoryWatch::parse_window(value), DEFAULT_STALL_WINDOW, "{:?}", value);
    }
    assert_eq!(MemoryWatch::parse_window(Some(" 8 ")), Duration::from_secs(8));
}

#[test]
fn the_warning_has_the_limit_and_its_level() {
    let one = out_of_memory_warning(1, Some(12 * GIB));
    assert!(one.contains("killed a process of the build (memory limit: 12 GB)"), "{one}");
    assert_eq!(output_level(&one), "warn");
    let many = out_of_memory_warning(7, Some(GIB / 2));
    assert!(many.contains("7 processes") && many.contains("512 MB"), "{many}");
    assert!(!out_of_memory_warning(1, None).contains("limit"));
}

#[test]
fn a_stopped_build_says_why_and_what_to_do() {
    let end = JobEnd {
        stalled: Some(WINDOW),
        was_killed: true,
        lost_a_process: true,
        memory_limit: Some(12 * GIB),
        ..Default::default()
    };
    let error = job_error(end.clone()).unwrap();
    for text in ["for lack of memory", "stopped moving", "10 minutes", "12 GB", "RECOMPILERR_WORKER_MEMORY", "swap", "CPU cores"] {
        assert!(error.contains(text), "no {text} in {error}");
    }
    assert!(is_out_of_memory_stall(&error));

    let cancelled = job_error(JobEnd { stopped: true, ..end.clone() });
    assert_eq!(cancelled.as_deref(), Some("build stopped"));
    // It ended well just before it was stopped
    assert_eq!(job_error(JobEnd { result: Some(None), ..end }), None);
}

#[test]
fn a_build_that_ends_by_itself_keeps_its_result() {
    let lost = JobEnd { lost_a_process: true, memory_limit: Some(12 * GIB), ..Default::default() };
    assert_eq!(job_error(JobEnd { result: Some(None), ..lost.clone() }), None);

    let failed = JobEnd { result: Some(Some("INCOMPATIBLE: another game".into())), ..lost };
    let error = job_error(failed.clone()).unwrap();
    assert!(error.starts_with("INCOMPATIBLE: another game. "), "{error}");
    assert!(error.contains("12 GB") && error.contains("RECOMPILERR_WORKER_MEMORY"), "{error}");
    assert!(!is_out_of_memory_stall(&error));

    let other = job_error(JobEnd { lost_a_process: false, ..failed });
    assert_eq!(other.as_deref(), Some("INCOMPATIBLE: another game"));
}

#[test]
fn a_killed_job_gives_the_limit_if_it_is_known() {
    let killed = JobEnd { was_killed: true, memory_limit: Some(12 * GIB), ..Default::default() };
    let error = job_error(killed.clone()).unwrap();
    assert!(error.contains("The build was killed") && error.contains("12 GB"), "{error}");
    let unknown = job_error(JobEnd { memory_limit: None, ..killed }).unwrap();
    assert!(unknown.contains("The build was killed") && !unknown.contains("limit"), "{unknown}");
}
