//! Per-process counters read straight from the kernel through macOS `libproc`, which counts what
//! `ps` and `top` cannot give as one cumulative reading: idle and interrupt wakeups, context
//! switches, Mach messages, and CPU per named thread. Every reader returns why it could not
//! read, never a zero.
//!
//! Units, as measured on this host: `proc_pid_rusage` times are Mach absolute time (converted
//! with `mach_timebase_info`); `proc_threadinfo` times are nanoseconds.

use std::time::Instant;

/// Why `idle_wakeups` is never reported as a process's figure. `rusage_info`'s `pkg_idle_wkups`
/// is the task ledger's `platform_idle_wakeups`, which xnu's `thread_unblock` credits only when
/// `ml_get_power_state` finds the whole CPU package idle (on arm64: every CPU idle). Its count
/// therefore follows the host's load, and on a busy host stays 0 however often the process wakes.
pub const PACKAGE_IDLE_ONLY: &str = "not this process's wakeups: the kernel counts a wakeup \
     here only when every CPU on the host was idle at that moment, so the count follows the \
     host's load; interrupt_wakeups counts this process's wakeups";

/// `(thread id, name, user + system ns)` for each thread of a process.
pub type ThreadCpu = Vec<(u64, String, u64)>;

/// One cumulative reading of a process.
#[derive(Debug, Clone, PartialEq)]
pub struct Counters {
    pub at: Instant,
    pub user_ns: u64,
    pub system_ns: u64,
    pub child_user_ns: u64,
    pub child_system_ns: u64,
    /// The kernel's package-idle wakeup count: see [`PACKAGE_IDLE_ONLY`].
    pub idle_wakeups: u64,
    pub interrupt_wakeups: u64,
    pub resident: u64,
    pub footprint: u64,
    /// Task-wide 32-bit counters; a delta is taken modulo 2^32.
    pub context_switches: u32,
    pub messages_sent: u32,
    pub messages_received: u32,
    pub unix_syscalls: u32,
    pub threads: u32,
    /// Each thread's CPU; `None` when not asked for.
    pub thread_cpu: Option<Result<ThreadCpu, String>>,
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{c_int, c_void};
    use std::sync::OnceLock;
    use std::time::Instant;

    use super::Counters;

    const RUSAGE_INFO_V2: c_int = 2;
    const PROC_ALL_PIDS: u32 = 1;
    const PROC_PPID_ONLY: u32 = 6;
    const PROC_PIDTASKINFO: c_int = 4;
    const PROC_PIDTHREADINFO: c_int = 5;
    const PROC_PIDLISTTHREADS: c_int = 6;
    const PATH_MAX: usize = 4096;

    // The kernel's layouts, field for field: the kernel writes every field, the reader uses some.
    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct RusageInfoV2 {
        uuid: [u8; 16],
        user_time: u64,
        system_time: u64,
        pkg_idle_wkups: u64,
        interrupt_wkups: u64,
        pageins: u64,
        wired_size: u64,
        resident_size: u64,
        phys_footprint: u64,
        proc_start_abstime: u64,
        proc_exit_abstime: u64,
        child_user_time: u64,
        child_system_time: u64,
        child_pkg_idle_wkups: u64,
        child_interrupt_wkups: u64,
        child_pageins: u64,
        child_elapsed_abstime: u64,
        diskio_bytesread: u64,
        diskio_byteswritten: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    #[allow(dead_code)]
    struct ProcTaskInfo {
        virtual_size: u64,
        resident_size: u64,
        total_user: u64,
        total_system: u64,
        threads_user: u64,
        threads_system: u64,
        policy: i32,
        faults: i32,
        pageins: i32,
        cow_faults: i32,
        messages_sent: i32,
        messages_received: i32,
        syscalls_mach: i32,
        syscalls_unix: i32,
        csw: i32,
        threadnum: i32,
        numrunning: i32,
        priority: i32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct ProcThreadInfo {
        user_time: u64,
        system_time: u64,
        cpu_usage: i32,
        policy: i32,
        run_state: i32,
        flags: i32,
        sleep_time: i32,
        curpri: i32,
        priority: i32,
        maxpriority: i32,
        name: [u8; 64],
    }

    #[repr(C)]
    #[derive(Default)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }

    // libproc and the Mach timebase are part of libSystem, which every macOS binary links.
    // `responsibility_get_pid_responsible_for_pid` is exported there too, unlisted in the SDK
    // headers: it is how a WebKit helper, which launchd starts, is tied to the app it serves.
    unsafe extern "C" {
        fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
        fn proc_pidinfo(
            pid: c_int,
            flavor: c_int,
            arg: u64,
            buffer: *mut c_void,
            buffersize: c_int,
        ) -> c_int;
        fn proc_listpids(kind: u32, typeinfo: u32, buffer: *mut c_void, buffersize: c_int)
        -> c_int;
        fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> c_int;
        fn responsibility_get_pid_responsible_for_pid(pid: c_int) -> c_int;
        fn getloadavg(loadavg: *mut f64, nelem: c_int) -> c_int;
    }

    fn os_error(what: &str, pid: u32) -> String {
        format!("{what} for pid {pid}: {}", std::io::Error::last_os_error())
    }

    fn timebase() -> Result<(u64, u64), String> {
        static TB: OnceLock<Result<(u64, u64), String>> = OnceLock::new();
        TB.get_or_init(|| {
            let mut info = MachTimebaseInfo::default();
            // SAFETY: `info` is a valid, writable mach_timebase_info_data_t.
            let rc = unsafe { mach_timebase_info(&mut info) };
            if rc != 0 || info.denom == 0 {
                Err(format!("mach_timebase_info failed ({rc})"))
            } else {
                Ok((u64::from(info.numer), u64::from(info.denom)))
            }
        })
        .clone()
    }

    fn pid_arg(pid: u32) -> Result<c_int, String> {
        c_int::try_from(pid).map_err(|_| format!("pid {pid} is out of range"))
    }

    pub fn read(pid: u32, threads: bool) -> Result<Counters, String> {
        let (numer, denom) = timebase()?;
        let ns = |abs: u64| (u128::from(abs) * u128::from(numer) / u128::from(denom)) as u64;
        let p = pid_arg(pid)?;
        let mut ru = RusageInfoV2::default();
        let at = Instant::now();
        // SAFETY: `ru` is a writable rusage_info_v2, the flavor asked for.
        if unsafe { proc_pid_rusage(p, RUSAGE_INFO_V2, (&raw mut ru).cast()) } != 0 {
            return Err(os_error("proc_pid_rusage", pid));
        }
        let mut ti = ProcTaskInfo::default();
        let size = std::mem::size_of::<ProcTaskInfo>() as c_int;
        // SAFETY: `ti` is a writable proc_taskinfo of `size` bytes.
        let got = unsafe { proc_pidinfo(p, PROC_PIDTASKINFO, 0, (&raw mut ti).cast(), size) };
        if got != size {
            return Err(os_error("proc_pidinfo(PROC_PIDTASKINFO)", pid));
        }
        Ok(Counters {
            at,
            user_ns: ns(ru.user_time),
            system_ns: ns(ru.system_time),
            child_user_ns: ns(ru.child_user_time),
            child_system_ns: ns(ru.child_system_time),
            idle_wakeups: ru.pkg_idle_wkups,
            interrupt_wakeups: ru.interrupt_wkups,
            resident: ru.resident_size,
            footprint: ru.phys_footprint,
            context_switches: ti.csw as u32,
            messages_sent: ti.messages_sent as u32,
            messages_received: ti.messages_received as u32,
            unix_syscalls: ti.syscalls_unix as u32,
            threads: ti.threadnum.max(0) as u32,
            thread_cpu: threads.then(|| thread_cpu(pid)),
        })
    }

    fn thread_cpu(pid: u32) -> Result<super::ThreadCpu, String> {
        let p = pid_arg(pid)?;
        // Room for more threads than any process here runs; a full buffer is reported, never
        // read as the whole list.
        let mut ids = vec![0u64; 8192];
        let bytes = (ids.len() * 8) as c_int;
        // SAFETY: `ids` is a writable buffer of `bytes` bytes.
        let got =
            unsafe { proc_pidinfo(p, PROC_PIDLISTTHREADS, 0, ids.as_mut_ptr().cast(), bytes) };
        if got <= 0 {
            return Err(os_error("proc_pidinfo(PROC_PIDLISTTHREADS)", pid));
        }
        if got >= bytes {
            return Err(format!(
                "pid {pid} has {} threads or more, past the {}-thread buffer",
                ids.len(),
                ids.len()
            ));
        }
        let mut out = Vec::new();
        for &id in &ids[..got as usize / 8] {
            // SAFETY: an all-zero proc_threadinfo is valid plain data.
            let mut info: ProcThreadInfo = unsafe { std::mem::zeroed() };
            let size = std::mem::size_of::<ProcThreadInfo>() as c_int;
            // SAFETY: `info` is a writable proc_threadinfo of `size` bytes.
            let n =
                unsafe { proc_pidinfo(p, PROC_PIDTHREADINFO, id, (&raw mut info).cast(), size) };
            // A thread that ended between the list and this read is simply not there.
            if n != size {
                continue;
            }
            let end = info
                .name
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(info.name.len());
            let name = String::from_utf8_lossy(&info.name[..end]).into_owned();
            out.push((id, name, info.user_time + info.system_time));
        }
        Ok(out)
    }

    fn list(kind: u32, typeinfo: u32) -> Result<Vec<u32>, String> {
        // Asked for twice the count the kernel reports, so pids started in between still fit.
        // SAFETY: a null buffer asks only for the size needed.
        let need = unsafe { proc_listpids(kind, typeinfo, std::ptr::null_mut(), 0) };
        if need < 0 {
            return Err(os_error("proc_listpids", typeinfo));
        }
        let mut pids = vec![0 as c_int; (need as usize / 4).max(16) * 2];
        let bytes = (pids.len() * 4) as c_int;
        // SAFETY: `pids` is a writable buffer of `bytes` bytes.
        let got = unsafe { proc_listpids(kind, typeinfo, pids.as_mut_ptr().cast(), bytes) };
        if got < 0 {
            return Err(os_error("proc_listpids", typeinfo));
        }
        if got >= bytes {
            return Err(format!(
                "proc_listpids filled its {}-pid buffer: the list may be cut",
                pids.len()
            ));
        }
        Ok(pids[..got as usize / 4]
            .iter()
            .filter(|&&p| p > 0)
            .map(|&p| p as u32)
            .collect())
    }

    pub fn all_pids() -> Result<Vec<u32>, String> {
        list(PROC_ALL_PIDS, 0)
    }

    pub fn children(pid: u32) -> Result<Vec<u32>, String> {
        list(PROC_PPID_ONLY, pid)
    }

    pub fn path(pid: u32) -> Result<String, String> {
        let p = pid_arg(pid)?;
        let mut buf = vec![0u8; PATH_MAX];
        // SAFETY: `buf` is a writable buffer of PATH_MAX bytes.
        let n = unsafe { proc_pidpath(p, buf.as_mut_ptr().cast(), PATH_MAX as u32) };
        if n <= 0 {
            return Err(os_error("proc_pidpath", pid));
        }
        buf.truncate(n as usize);
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    pub fn responsible(pid: u32) -> Result<u32, String> {
        let p = pid_arg(pid)?;
        // SAFETY: takes and returns a plain pid.
        let r = unsafe { responsibility_get_pid_responsible_for_pid(p) };
        if r <= 0 {
            Err(os_error("responsibility_get_pid_responsible_for_pid", pid))
        } else {
            Ok(r as u32)
        }
    }

    pub fn load_average() -> Result<[f64; 3], String> {
        let mut l = [0f64; 3];
        // SAFETY: `l` has room for the three averages asked for.
        let n = unsafe { getloadavg(l.as_mut_ptr(), 3) };
        if n == 3 {
            Ok(l)
        } else {
            Err(format!("getloadavg returned {n} of 3 averages"))
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::Counters;

    const WHY: &str = "per-process counters are read through macOS libproc; this host is not macOS";

    pub fn read(_: u32, _: bool) -> Result<Counters, String> {
        Err(WHY.into())
    }
    pub fn all_pids() -> Result<Vec<u32>, String> {
        Err(WHY.into())
    }
    pub fn children(_: u32) -> Result<Vec<u32>, String> {
        Err(WHY.into())
    }
    pub fn path(_: u32) -> Result<String, String> {
        Err(WHY.into())
    }
    pub fn responsible(_: u32) -> Result<u32, String> {
        Err(WHY.into())
    }
    pub fn load_average() -> Result<[f64; 3], String> {
        Err(WHY.into())
    }
}

pub use imp::{all_pids, children, load_average, path, read, responsible};

/// Whether `pid` still runs: its path can no longer be read once it is gone.
pub fn alive(pid: u32) -> bool {
    path(pid).is_ok()
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[repr(C)]
    struct Timeval {
        sec: i64,
        usec: i32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct Rusage {
        utime: Timeval,
        stime: Timeval,
        rest: [i64; 14],
    }

    #[repr(C)]
    struct Timespec {
        sec: std::ffi::c_long,
        nsec: std::ffi::c_long,
    }

    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
        fn clock_gettime(clock: std::ffi::c_int, time: *mut Timespec) -> std::ffi::c_int;
    }

    fn thread_cpu_ns() -> u64 {
        const CLOCK_THREAD_CPUTIME_ID: std::ffi::c_int = 16;
        let mut time = Timespec { sec: 0, nsec: 0 };
        // SAFETY: the macOS clock id selects this thread; `time` has the SDK's timespec layout.
        assert_eq!(
            unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut time) },
            0
        );
        timespec_ns(&time)
    }

    fn timespec_ns(time: &Timespec) -> u64 {
        u64::try_from(time.sec).unwrap() * 1_000_000_000 + u64::try_from(time.nsec).unwrap()
    }

    #[test]
    fn thread_clock_conversion_keeps_whole_seconds() {
        assert_eq!(timespec_ns(&Timespec { sec: 2, nsec: 345 }), 2_000_000_345);
    }

    /// This process's CPU time from `getrusage`, a second kernel source in plain microseconds:
    /// the yardstick the libproc readings are held to.
    fn own_cpu_ns() -> u64 {
        // SAFETY: an all-zero rusage is valid plain data.
        let mut r: Rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `r` is a writable struct rusage; 0 is RUSAGE_SELF.
        assert_eq!(unsafe { getrusage(0, &mut r) }, 0);
        let us = |t: &Timeval| t.sec as u64 * 1_000_000 + t.usec as u64;
        (us(&r.utime) + us(&r.stime)) * 1000
    }

    /// Other threads cannot satisfy this thread's CPU budget.
    fn burn(ns: u64) {
        let start = thread_cpu_ns();
        let cap = Instant::now() + Duration::from_secs(60);
        let mut x = 0u64;
        while thread_cpu_ns() - start < ns {
            assert!(
                Instant::now() < cap,
                "could not burn {ns} ns of CPU in 60 s"
            );
            for _ in 0..10_000 {
                x = std::hint::black_box(x.wrapping_add(1));
            }
        }
    }

    fn ratio(read_ns: u64, truth_ns: u64) -> f64 {
        read_ns as f64 / truth_ns as f64
    }

    #[test]
    fn cpu_time_reads_in_real_nanoseconds() {
        let me = std::process::id();
        let a = read(me, false).unwrap();
        let t0 = own_cpu_ns();
        burn(200_000_000);
        let truth = own_cpu_ns() - t0;
        let b = read(me, false).unwrap();
        let got = b.user_ns + b.system_ns - a.user_ns - a.system_ns;
        // A wrong unit is off by the timebase ratio (125/3 here), far outside this band.
        let r = ratio(got, truth);
        assert!((0.8..1.25).contains(&r), "read {got} ns against {truth} ns");
        assert!(b.resident > 0 && b.footprint > 0 && b.threads >= 1);
    }

    #[test]
    fn a_named_thread_shows_its_own_cpu() {
        let (tx, rx) = std::sync::mpsc::channel::<u64>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
        let (noise_tx, noise_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::Builder::new()
            .name("perf-probe-spin".into())
            .spawn(move || {
                let t0 = thread_cpu_ns();
                ready_tx.send(()).unwrap();
                noise_rx.recv().unwrap();
                burn(200_000_000);
                tx.send(thread_cpu_ns() - t0).unwrap();
                done_rx.recv().ok();
            })
            .unwrap();
        ready_rx.recv().unwrap();
        // CPU used by a different thread inside the measurement window must not enter its truth.
        burn(400_000_000);
        noise_tx.send(()).unwrap();
        let truth = rx.recv().unwrap();
        let got = read(std::process::id(), true).unwrap();
        done_tx.send(()).unwrap();
        t.join().unwrap();
        let threads = got.thread_cpu.unwrap().unwrap();
        let (_, _, ns) = threads
            .iter()
            .find(|(_, name, _)| name == "perf-probe-spin")
            .expect("the named thread is listed");
        let r = ratio(*ns, truth);
        assert!((0.8..1.25).contains(&r), "read {ns} ns against {truth} ns");
    }

    #[test]
    fn a_child_is_listed_under_its_parent_with_its_path() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .spawn()
            .unwrap();
        let pid = child.id();
        let kids = children(std::process::id()).unwrap();
        let all = all_pids().unwrap();
        let p = path(pid).unwrap();
        let running = alive(pid);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(kids.contains(&pid), "{pid} not in {kids:?}");
        assert!(all.contains(&pid));
        assert!(all.contains(&std::process::id()));
        // The kernel lists its own task as pid 0, which is no process to read.
        assert!(!all.contains(&0));
        assert!(p.ends_with("/sleep"), "{p}");
        assert!(running);
    }

    /// A child is held to its parent's responsible process, or to itself when its spawn
    /// disclaimed it; either way the value is a real pid. Measured under nextest: the test
    /// process, its child and nextest itself are each their own responsible process.
    #[test]
    fn a_child_is_held_to_its_parents_responsible_process_or_itself() {
        let own = std::process::id();
        let me = responsible(own).unwrap();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .spawn()
            .unwrap();
        let pid = child.id();
        let theirs = responsible(pid);
        let me_alive = alive(me);
        child.kill().unwrap();
        child.wait().unwrap();
        let theirs = theirs.unwrap();
        assert!(
            theirs == pid || theirs == me,
            "child {pid} held to {theirs}, own {own} to {me}"
        );
        assert!(me > 1 && me_alive, "own {own} held to {me}");
    }

    /// The averages agree with `sysctl vm.loadavg`, a second reading of the same kernel values.
    #[test]
    fn the_load_average_is_the_kernels() {
        let ours = load_average().unwrap();
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        let theirs: Vec<f64> = text
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        assert_eq!(theirs.len(), 3, "{text}");
        // The 1-minute average moves between two reads; the 15-minute one barely does.
        let bands = [2.0, 0.5, 0.25];
        for i in 0..3 {
            assert!(
                (ours[i] - theirs[i]).abs() <= bands[i] + theirs[i] * 0.05,
                "{ours:?} against {theirs:?}"
            );
        }
        assert!(ours.iter().all(|l| l.is_finite() && *l >= 0.0));
    }

    /// A process with more than a thousand threads is read whole: the thread list's buffer is
    /// sized in bytes, eight per thread id.
    #[test]
    fn every_thread_of_a_busy_process_is_listed() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        let parked: Vec<_> = (0..1100)
            .map(|_| {
                let rx = rx.clone();
                std::thread::Builder::new()
                    .stack_size(64 * 1024)
                    .spawn(move || {
                        // Parked until the sender drops; either error also means the read is done.
                        let _ = rx.lock().map(|r| r.recv());
                    })
                    .unwrap()
            })
            .collect();
        let got = read(std::process::id(), true).unwrap();
        drop(tx);
        for t in parked {
            t.join().unwrap();
        }
        let threads = got.thread_cpu.unwrap().unwrap();
        assert!(threads.len() > 1100, "{} threads listed", threads.len());
        assert!(got.threads > 1100);
    }

    /// Each timed sleep ends in a timer interrupt that wakes this process, so its wakeups are
    /// seen as interrupt wakeups. The package-idle count beside it is printed, not asserted:
    /// it moves only when the whole host was idle at a wake.
    #[test]
    fn timed_sleeps_are_counted_as_this_processs_interrupt_wakeups() {
        let me = std::process::id();
        let a = read(me, false).unwrap();
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let b = read(me, false).unwrap();
        let interrupt = b.interrupt_wakeups - a.interrupt_wakeups;
        eprintln!(
            "200 timed sleeps: interrupt wakeups {interrupt}, package-idle wakeups {}, load {:?}",
            b.idle_wakeups - a.idle_wakeups,
            load_average()
        );
        assert!(
            (150..2000).contains(&interrupt),
            "200 timed sleeps read as {interrupt} interrupt wakeups"
        );
    }

    #[test]
    fn a_process_that_ended_reads_as_a_reason_not_a_zero() {
        let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let err = read(pid, true).unwrap_err();
        assert!(err.contains(&pid.to_string()), "{err}");
        assert!(!alive(pid));
    }
}
