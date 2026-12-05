//! The writer's page cache while an ingest applies its result.
//!
//! An ingest applies its whole result in one transaction. Once the writer's
//! cache is full of changed pages, SQLite spills them to the write-ahead log
//! mid-transaction, and each later read of a spilled page searches the log's
//! index, so a large apply slows as the log grows. The writer takes a larger
//! cache for that one transaction and frees the pages above its usual size
//! when it ends. On macOS the process's footprint (the memory the system
//! charges it, as Activity Monitor shows) then gave back most of what the
//! raised cache took. That was measured once, with the test
//! `measure_resident_memory_around_the_apply`, which writes one table in a
//! process that allocates almost nothing else: the best case. A real ingest
//! is not measured, and Linux is not measured. Resident size as `ps`
//! reports it stayed high in the measure; the likely reason, not proven, is
//! that the allocator leaves freed pages resident, marked reusable, until the
//! system needs them. The test prints these numbers when run by hand. SQLite grows
//! a cache only as pages are used, so a small apply takes no more memory
//! (sqlite.org/pragma.html, `cache_size`: "Cache memory is allocated in smaller
//! chunks on an as-needed basis").
//!
//! The larger cache is an eighth of the machine's physical memory, at most
//! 4 GiB, and never below the cache every connection keeps. The memory is read
//! once per process, at its first apply: `hw.memsize` on Apple systems,
//! physical pages times the page size on other Unix systems. On Linux the
//! smaller of that and the memory limit of the cgroup mounted at
//! `/sys/fs/cgroup` counts: `memory.max` (cgroup v2), else
//! `memory/memory.limit_in_bytes` (cgroup v1). A container that has its own
//! cgroup namespace sees its own limit there. A process in a nested cgroup on a
//! host without that namespace sees the root's file, so its own limit is not
//! read; the Linux path is not measured. Where the system does not report the
//! memory, the apply keeps the usual cache and stderr says why.
//!
//! The ceiling holds per store, not per machine: each store handle's writer
//! may take it during its own apply. Nothing bounds how many stores apply at
//! once. Each process that runs an ingest applies through its own handle (the
//! `hylla ingest` command, and each MCP server, which binds one store), so
//! several ingests into several corpus stores at once may together take a
//! ceiling each.

use std::io::Write;
use std::sync::OnceLock;

use rusqlite::Connection;

use crate::conn::CACHE_KIB;

/// The most the writer's cache grows to while an ingest applies, in bytes:
/// enough that a large first ingest keeps most of its changed pages in memory.
pub(crate) const APPLY_CACHE_CEILING_BYTES: u64 = 4 << 30;

/// The apply's cache takes at most one part in this many of the machine's
/// memory, so a 16 GiB Mac grows it to 2 GiB.
pub(crate) const APPLY_CACHE_MEMORY_SHARE: u64 = 8;

/// The writer's cache during an apply, in KiB, on a machine with
/// `physical_memory_bytes` of memory: the smaller of the ceiling and the
/// share, and never below the cache every connection keeps. `None` when the
/// memory is unknown: then the apply raises nothing and keeps the size in
/// force.
pub(crate) fn apply_cache_kib(physical_memory_bytes: Option<u64>) -> Option<i64> {
    let memory = physical_memory_bytes?;
    let bytes = (memory / APPLY_CACHE_MEMORY_SHARE).min(APPLY_CACHE_CEILING_BYTES);
    Some(i64::try_from(bytes / 1024).map_or(CACHE_KIB, |kib| kib.max(CACHE_KIB)))
}

/// [`apply_cache_kib`] for this machine, with its memory read once per
/// process.
pub(crate) fn apply_cache_kib_here() -> Option<i64> {
    static KIB: OnceLock<Option<i64>> = OnceLock::new();
    *KIB.get_or_init(|| apply_cache_kib(physical_memory_bytes()))
}

/// The machine's physical memory in bytes, or `None` when the system does
/// not report it. A missing answer is said on stderr with its reason, so an
/// apply that keeps the usual cache is seen.
fn physical_memory_bytes() -> Option<u64> {
    read_physical_memory()
        .inspect_err(|error| {
            say(format_args!(
                "the machine's memory is unknown, so an ingest applies with the \
                 writer's usual page cache: {error}"
            ));
        })
        .ok()
}

/// The memory `hw.memsize` reports: a `u64` of bytes.
#[cfg(target_vendor = "apple")]
fn read_physical_memory() -> std::io::Result<u64> {
    let mut bytes: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: the name is NUL-ended, `bytes` is a live, writable u64 and
    // `len` holds its size, and no new value is given.
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if len != std::mem::size_of::<u64>() || bytes == 0 {
        return Err(std::io::Error::other(format!(
            "hw.memsize gave {bytes} in {len} bytes"
        )));
    }
    Ok(bytes)
}

/// The memory `sysconf` reports: physical pages times the page size; on
/// Linux no more than the cgroup's memory limit.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn read_physical_memory() -> std::io::Result<u64> {
    let host = read_host_memory()?;
    #[cfg(target_os = "linux")]
    let host = memory_within_limit(host, cgroup_memory_limit());
    Ok(host)
}

/// Physical pages times the page size, as `sysconf` reports them.
#[cfg(all(unix, not(target_vendor = "apple")))]
fn read_host_memory() -> std::io::Result<u64> {
    // SAFETY: `sysconf` only reads a system value; it takes no pointer.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    // SAFETY: as above.
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    memory_from_pages(pages, page_size).ok_or_else(|| {
        // Only a -1 sets the error number; any other bad answer would show a
        // stale one.
        let cause = if pages == -1 || page_size == -1 {
            format!(" ({})", std::io::Error::last_os_error())
        } else {
            String::new()
        };
        std::io::Error::other(format!(
            "sysconf gave {pages} pages of {page_size} bytes{cause}"
        ))
    })
}

#[cfg(not(unix))]
fn read_physical_memory() -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this system has no memory reader here",
    ))
}

/// The memory limit of the cgroup mounted at `/sys/fs/cgroup`, in bytes;
/// `None` when there is no limit or no file says one. Text that is not a
/// limit is said on stderr and counts as no limit.
#[cfg(target_os = "linux")]
fn cgroup_memory_limit() -> Option<u64> {
    const FILES: [&str; 2] = [
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ];
    let (path, text) = FILES
        .iter()
        .find_map(|path| Some((path, std::fs::read_to_string(path).ok()?)))?;
    cgroup_limit_from(&text)
        .inspect_err(|error| {
            say(format_args!(
                "{path} holds {:?}, not a memory limit, so the host's memory \
                 counts: {error}",
                text.trim()
            ));
        })
        .ok()
        .flatten()
}

/// The limit a cgroup memory file states: `None` for "max" (cgroup v2's
/// no limit), else its number of bytes. Cgroup v1 states no limit as a
/// number near `i64::MAX`, which [`memory_within_limit`] leaves to the host.
#[cfg(any(test, target_os = "linux"))]
fn cgroup_limit_from(text: &str) -> Result<Option<u64>, std::num::ParseIntError> {
    match text.trim() {
        "max" => Ok(None),
        number => number.parse().map(Some),
    }
}

/// The host's memory, lowered to a cgroup's `limit` when it has one.
#[cfg(any(test, target_os = "linux"))]
fn memory_within_limit(host: u64, limit: Option<u64>) -> u64 {
    limit.map_or(host, |limit| host.min(limit))
}

/// `pages` of `page_size` bytes, or `None` for an answer that is not a
/// size: `sysconf` gives -1 when it fails, and nothing, or more bytes than a
/// `u64` holds, is no machine's memory.
#[cfg(any(test, all(unix, not(target_vendor = "apple"))))]
fn memory_from_pages(pages: std::ffi::c_long, page_size: std::ffi::c_long) -> Option<u64> {
    let pages = u64::try_from(pages).ok().filter(|&pages| pages > 0)?;
    let page_size = u64::try_from(page_size).ok().filter(|&size| size > 0)?;
    pages.checked_mul(page_size)
}

/// Runs `write` with the connection's cache raised to `kib` KiB, then puts
/// back the size it found, whether `write` returned, failed or panicked. No
/// `kib`, or a cache already at least `kib`, leaves the size as it is, so a
/// nested call changes nothing. The cache only speeds the write, so a size
/// SQLite will not read or change is said on stderr and `write` runs at the
/// size in force.
///
/// # Errors
/// What `write` returns.
pub(crate) fn with_writer_cache<T, E>(
    conn: &mut Connection,
    kib: Option<i64>,
    write: impl FnOnce(&mut Connection) -> Result<T, E>,
) -> Result<T, E> {
    let Some(kib) = kib else {
        return write(conn);
    };
    let before = match raise(conn, kib) {
        Ok(before) => before,
        Err(error) => {
            say(format_args!(
                "the ingest applies with the writer's usual page cache; SQLite \
                 refused to read or raise its size: {error}"
            ));
            None
        }
    };
    let Some(before) = before else {
        return write(conn);
    };
    let restore = RestoreCache { conn, before };
    write(&mut *restore.conn)
}

/// Raises the cache to `kib` KiB when it is smaller, and returns the
/// `cache_size` value it found; `None` when the size stays as it is.
fn raise(conn: &Connection, kib: i64) -> rusqlite::Result<Option<i64>> {
    let before: i64 = conn.pragma_query_value(None, "cache_size", |row| row.get(0))?;
    if kib <= size_in_kib(conn, before)? {
        return Ok(None);
    }
    conn.pragma_update(None, "cache_size", -kib)?;
    Ok(Some(before))
}

/// A `cache_size` value in KiB: SQLite reads a negative value as KiB and a
/// positive one as pages (sqlite.org/pragma.html, `cache_size`).
fn size_in_kib(conn: &Connection, cache_size: i64) -> rusqlite::Result<i64> {
    if cache_size < 0 {
        return Ok(cache_size.saturating_neg());
    }
    let page_size: i64 = conn.pragma_query_value(None, "page_size", |row| row.get(0))?;
    Ok(cache_size.saturating_mul(page_size) / 1024)
}

/// Puts a connection's cache size back to `before` when dropped. Setting the
/// lower size frees the unused pages above it to the allocator at once: SQLite's
/// page cache
/// trims itself to a new limit when the limit is set (`pcache1Cachesize` in
/// the pinned SQLite source; the pragma page does not say), so no
/// `shrink_memory` or `sqlite3_db_release_memory` is needed: each would
/// also drop the pages the writer keeps under its usual size, and neither,
/// nor the allocator's own release call, lowered the footprint further in the
/// one macOS measure of `measure_resident_memory_around_the_apply` (best case:
/// one table, almost no other allocation; a real ingest and Linux are not
/// measured).
struct RestoreCache<'c> {
    conn: &'c mut Connection,
    before: i64,
}

impl Drop for RestoreCache<'_> {
    fn drop(&mut self) {
        // A restore SQLite refuses leaves the larger cache, which costs memory
        // only, so it never turns a finished write into an error; it is said
        // on stderr so the held memory is seen.
        if let Err(error) = self.conn.pragma_update(None, "cache_size", self.before) {
            say(format_args!(
                "the writer keeps its raised page cache; SQLite refused the \
                 restore to {}: {error}",
                self.before
            ));
        }
    }
}

/// Says `message` on stderr. A stderr that cannot be written loses the line
/// and never panics: a panic in [`RestoreCache`]'s drop during an unwind
/// would abort the process, and after a commit would turn a finished write
/// into a failure.
fn say(message: std::fmt::Arguments<'_>) {
    say_to(&mut std::io::stderr(), message);
}

fn say_to(out: &mut impl Write, message: std::fmt::Arguments<'_>) {
    let _ = writeln!(out, "hylla-storage-sqlite: {message}");
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_char, c_int, c_long, c_void};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use rusqlite::ffi;

    use super::*;

    const GIB: u64 = 1 << 30;
    const KIB_PER_GIB: i64 = 1 << 20;

    /// The value `PRAGMA cache_size` reports.
    fn cache_size(conn: &Connection) -> i64 {
        conn.pragma_query_value(None, "cache_size", |row| row.get(0))
            .unwrap()
    }

    /// Bytes the connection's page cache holds now, as SQLite counts them.
    fn cache_used_bytes(conn: &Connection) -> i64 {
        let (mut current, mut highwater) = (0, 0);
        // SAFETY: the handle lives as long as the borrow of `conn`, and the
        // call only writes the two counters into these locals.
        let code = unsafe {
            ffi::sqlite3_db_status(
                conn.handle(),
                ffi::SQLITE_DBSTATUS_CACHE_USED,
                &mut current,
                &mut highwater,
                0,
            )
        };
        assert_eq!(code, ffi::SQLITE_OK);
        i64::from(current)
    }

    #[test]
    fn the_apply_cache_is_the_smaller_of_the_ceiling_and_an_eighth_of_memory() {
        let cases = [
            (
                "64 GiB takes the ceiling",
                Some(64 * GIB),
                Some(4 * KIB_PER_GIB),
            ),
            (
                "32 GiB takes the ceiling",
                Some(32 * GIB),
                Some(4 * KIB_PER_GIB),
            ),
            (
                "16 GiB takes an eighth",
                Some(16 * GIB),
                Some(2 * KIB_PER_GIB),
            ),
            ("8 GiB takes an eighth", Some(8 * GIB), Some(KIB_PER_GIB)),
            ("unknown memory raises nothing", None, None),
            (
                "256 MiB keeps the usual cache",
                Some(GIB / 4),
                Some(CACHE_KIB),
            ),
            ("no memory keeps the usual cache", Some(0), Some(CACHE_KIB)),
            (
                "the most memory takes the ceiling",
                Some(u64::MAX),
                Some(4 * KIB_PER_GIB),
            ),
        ];
        for (name, memory, want) in cases {
            assert_eq!(apply_cache_kib(memory), want, "{name}");
        }
    }

    /// Pages times page size, and no memory for an answer that is not a
    /// size: a refusal (-1), nothing, or more bytes than a `u64` holds.
    #[test]
    fn the_memory_is_pages_times_page_size_and_a_bad_answer_is_none() {
        let cases: [(&str, c_long, c_long, Option<u64>); 7] = [
            ("16 GiB of 4 KiB pages", 4 << 20, 4096, Some(16 * GIB)),
            ("16 GiB of 16 KiB pages", 1 << 20, 16_384, Some(16 * GIB)),
            ("pages refused", -1, 4096, None),
            ("page size refused", 4 << 20, -1, None),
            ("no pages", 0, 4096, None),
            ("no page size", 4 << 20, 0, None),
            (
                "the largest answers",
                c_long::MAX,
                c_long::MAX,
                // Only a 64-bit `c_long` can give more bytes than a u64 holds.
                if size_of::<c_long>() == 8 {
                    None
                } else {
                    Some(u64::try_from(c_long::MAX).unwrap().pow(2))
                },
            ),
        ];
        for (name, pages, page_size, want) in cases {
            assert_eq!(memory_from_pages(pages, page_size), want, "{name}");
        }
    }

    /// A cgroup memory file: "max" is no limit, a number is the limit in
    /// bytes, and any other text is not a limit.
    #[test]
    fn a_cgroup_file_gives_its_limit_and_max_is_none() {
        let cases = [
            ("v2 no limit", "max\n", Ok(None)),
            ("v2 no limit, no newline", "max", Ok(None)),
            ("2 GiB with a newline", "2147483648\n", Ok(Some(2 * GIB))),
            ("no memory at all", "0\n", Ok(Some(0))),
            (
                "v1 no limit is a huge number",
                "9223372036854771712\n",
                Ok(Some(9_223_372_036_854_771_712)),
            ),
            ("empty", "", Err(())),
            ("garbage", "lots\n", Err(())),
            ("negative", "-1\n", Err(())),
        ];
        for (name, text, want) in cases {
            assert_eq!(cgroup_limit_from(text).map_err(|_| ()), want, "{name}");
        }
    }

    /// A container's limit lowers the host's memory and never raises it, so
    /// a 2 GiB container on a 64 GiB host applies with a 256 MiB cache.
    #[test]
    fn a_container_limit_below_the_host_sets_the_memory() {
        let cases = [
            ("no limit keeps the host", 64 * GIB, None, 64 * GIB),
            ("a lower limit wins", 64 * GIB, Some(2 * GIB), 2 * GIB),
            (
                "a higher limit keeps the host",
                16 * GIB,
                Some(64 * GIB),
                16 * GIB,
            ),
            (
                "v1's huge no-limit keeps the host",
                16 * GIB,
                Some(9_223_372_036_854_771_712),
                16 * GIB,
            ),
            ("a zero limit is zero", 16 * GIB, Some(0), 0),
        ];
        for (name, host, limit, want) in cases {
            assert_eq!(memory_within_limit(host, limit), want, "{name}");
        }
        assert_eq!(
            apply_cache_kib(Some(memory_within_limit(64 * GIB, Some(2 * GIB)))),
            Some(256 * 1024),
            "2 GiB container on a 64 GiB host"
        );
    }

    /// The system reports this machine's memory. No exact size: the test runs
    /// on any Mac and on the hosted Linux and macOS runners.
    #[test]
    fn this_machine_reports_its_memory() {
        let bytes = physical_memory_bytes().expect("the system reports its memory");
        assert!(bytes >= GIB, "{bytes} bytes");
        assert_eq!(bytes % 4096, 0, "{bytes} bytes are whole pages");
    }

    /// A stderr that refuses every write.
    struct BrokenPipe;

    impl Write for BrokenPipe {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    /// A line goes out with the crate's name; a stderr that cannot be
    /// written loses it without a panic.
    #[test]
    fn a_line_says_the_crate_and_a_broken_stderr_loses_it_quietly() {
        let mut seen = Vec::new();
        say_to(&mut seen, format_args!("size {}", 7));
        assert_eq!(
            String::from_utf8(seen).unwrap(),
            "hylla-storage-sqlite: size 7\n"
        );
        say_to(&mut BrokenPipe, format_args!("lost"));
    }

    #[derive(Debug)]
    struct Refused;

    impl From<rusqlite::Error> for Refused {
        fn from(_: rusqlite::Error) -> Self {
            Self
        }
    }

    /// The raised size holds inside `write` and the size found before comes
    /// back however `write` ends.
    #[test]
    fn the_writer_cache_is_raised_inside_and_restored_however_the_write_ends() {
        const RAISED: i64 = 128 * 1024;
        type Ending = fn(&mut Connection) -> Result<(), Refused>;
        let cases: [(&str, Ending); 3] = [
            ("returned", |_| Ok(())),
            ("failed", |_| Err(Refused)),
            ("panicked", |_| panic!("write panicked")),
        ];
        for (name, end) in cases {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.pragma_update(None, "cache_size", -CACHE_KIB).unwrap();
            let mut inside = None;
            let _ended = catch_unwind(AssertUnwindSafe(|| {
                with_writer_cache(&mut conn, Some(RAISED), |conn| {
                    inside = Some(cache_size(conn));
                    end(conn)
                })
            }));
            assert_eq!(inside, Some(-RAISED), "{name}: inside");
            assert_eq!(cache_size(&conn), -CACHE_KIB, "{name}: after");
        }
    }

    /// A nested apply finds the cache already raised and leaves it; repeated
    /// applies each restore the base.
    #[test]
    fn nested_and_repeated_raises_leave_the_base_size() {
        const RAISED: i64 = 128 * 1024;
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "cache_size", -CACHE_KIB).unwrap();
        for round in 0..2 {
            let seen = with_writer_cache(&mut conn, Some(RAISED), |conn| {
                let outer = cache_size(conn);
                let inner = with_writer_cache(conn, Some(RAISED), |conn| {
                    Ok::<_, Refused>(cache_size(conn))
                })?;
                Ok::<_, Refused>((outer, inner, cache_size(conn)))
            })
            .unwrap();
            assert_eq!(seen, (-RAISED, -RAISED, -RAISED), "round {round}");
            assert_eq!(cache_size(&conn), -CACHE_KIB, "round {round}: after");
        }
    }

    /// A size no larger than the one in force changes nothing, whether the
    /// size in force is given in KiB or in pages.
    #[test]
    fn a_raise_no_larger_than_the_size_in_force_changes_nothing() {
        let cases = [
            ("same KiB", -CACHE_KIB, CACHE_KIB),
            ("fewer KiB", -CACHE_KIB, CACHE_KIB / 2),
            // 20000 pages of 4096 bytes are 80000 KiB.
            ("pages above it", 20_000, CACHE_KIB),
        ];
        for (name, base, kib) in cases {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.pragma_update(None, "cache_size", base).unwrap();
            let inside = with_writer_cache(&mut conn, Some(kib), |conn| {
                Ok::<_, Refused>(cache_size(conn))
            })
            .unwrap();
            assert_eq!(inside, base, "{name}");
        }
    }

    /// Lowering the size back frees the pages above it at once: SQLite's
    /// page cache drops unused pages over a new limit when the limit is set
    /// (`pcache1Cachesize` in the pinned SQLite source), and the cache's use,
    /// as `sqlite3_db_status` counts it, falls back under the base.
    #[test]
    fn restoring_the_size_gives_the_memory_back() {
        const BASE_KIB: i64 = 1024;
        const RAISED_KIB: i64 = 32 * 1024;
        let dir = tempfile::tempdir().unwrap();
        let mut conn = Connection::open(dir.path().join("cache.db")).unwrap();
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.pragma_update(None, "cache_size", -BASE_KIB).unwrap();
        conn.execute_batch("CREATE TABLE pages (body BLOB)")
            .unwrap();
        let used_inside = with_writer_cache(&mut conn, Some(RAISED_KIB), |conn| {
            let tx = conn.transaction()?;
            // About 8 MiB of rows, all held in the raised cache.
            tx.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
                 INSERT INTO pages SELECT randomblob(4000) FROM n",
                (),
            )?;
            tx.commit()?;
            Ok::<_, Refused>(cache_used_bytes(conn))
        })
        .unwrap();
        let used_after = cache_used_bytes(&conn);
        assert!(used_inside > 4 * 1024 * 1024, "inside: {used_inside}");
        assert!(
            used_after < 2 * BASE_KIB * 1024,
            "after: {used_after} of {used_inside}"
        );
    }

    /// This process's memory now, as one line of `name=KiB` pairs: the
    /// resident memory `ps` reports and, on Apple systems, the footprint
    /// (what Activity Monitor shows) and what the default allocator holds in
    /// use and in all. Read-only: it runs `ps` and signals nothing.
    fn memory_now() -> String {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        let rss: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        format!("rss_kib={rss}{}", apple_memory())
    }

    /// The footprint and the default allocator's counts, on Apple systems.
    #[cfg(target_vendor = "apple")]
    fn apple_memory() -> String {
        /// `rusage_info_v0` from `<sys/resource.h>`.
        #[repr(C)]
        #[derive(Default)]
        struct RusageV0 {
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
        }
        /// `malloc_statistics_t` from `<malloc/malloc.h>`.
        #[repr(C)]
        #[derive(Default)]
        struct MallocStatistics {
            blocks_in_use: u32,
            size_in_use: usize,
            max_size_in_use: usize,
            size_allocated: usize,
        }
        unsafe extern "C" {
            fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut RusageV0) -> c_int;
            fn malloc_zone_statistics(zone: *mut c_void, stats: *mut MallocStatistics);
        }
        let mut usage = RusageV0::default();
        let pid = c_int::try_from(std::process::id()).unwrap();
        // SAFETY: flavor 0 is `RUSAGE_INFO_V0`, and `usage` is a live,
        // writable struct of its layout.
        let code = unsafe { proc_pid_rusage(pid, 0, &raw mut usage) };
        assert_eq!(code, 0);
        let mut stats = MallocStatistics::default();
        // SAFETY: a null zone sums every zone into `stats`, a live, writable
        // struct of its layout.
        unsafe { malloc_zone_statistics(std::ptr::null_mut(), &raw mut stats) };
        format!(
            " footprint_kib={} malloc_in_use_kib={} malloc_allocated_kib={}",
            usage.phys_footprint / 1024,
            stats.size_in_use / 1024,
            stats.size_allocated / 1024
        )
    }

    #[cfg(not(target_vendor = "apple"))]
    fn apple_memory() -> String {
        String::new()
    }

    /// Asks the system allocator to hand its free memory back to the system,
    /// and names the call it made.
    #[cfg(target_vendor = "apple")]
    fn allocator_release() -> &'static str {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone asks every zone, and a goal of 0 asks for all
        // it can give; the call takes no other pointer.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
        "malloc_zone_pressure_relief"
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    fn allocator_release() -> &'static str {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> c_int;
        }
        // SAFETY: the call takes no pointer and only trims free heap.
        unsafe { malloc_trim(0) };
        "malloc_trim"
    }

    #[cfg(not(any(target_vendor = "apple", all(target_os = "linux", target_env = "gnu"))))]
    fn allocator_release() -> &'static str {
        "no_release_call"
    }

    /// Whether the memory of the raised cache goes back to the system after
    /// the restore. It prints this process's memory before the apply, at its
    /// end inside the raised cache, after the restore, after
    /// `sqlite3_db_release_memory`, after the allocator's own release call,
    /// and after `shrink_memory`, which also drops the usual cache. It
    /// judges nothing but that the raised cache was used.
    #[test]
    #[ignore = "a measure, run by hand: it prints and judges nothing"]
    fn measure_resident_memory_around_the_apply() {
        const RAISED_KIB: i64 = 512 * 1024;
        // About 400 MiB of rows, all held in the raised cache.
        const ROWS: i64 = 100_000;
        let dir = tempfile::tempdir().unwrap();
        let mut conn = Connection::open(dir.path().join("cache.db")).unwrap();
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        conn.pragma_update(None, "cache_size", -CACHE_KIB).unwrap();
        conn.execute_batch("CREATE TABLE pages (body BLOB)")
            .unwrap();
        let mut seen = vec![("before", memory_now(), cache_used_bytes(&conn))];
        let during = with_writer_cache(&mut conn, Some(RAISED_KIB), |conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1)
                 INSERT INTO pages SELECT randomblob(4000) FROM n",
                [ROWS],
            )?;
            let during = ("during", memory_now(), cache_used_bytes(&tx));
            tx.commit()?;
            Ok::<_, rusqlite::Error>(during)
        })
        .unwrap();
        let used_inside = during.2;
        seen.push(during);
        seen.push(("after_restore", memory_now(), cache_used_bytes(&conn)));
        // SAFETY: the handle lives as long as the borrow of `conn`.
        let code = unsafe { ffi::sqlite3_db_release_memory(conn.handle()) };
        assert_eq!(code, ffi::SQLITE_OK);
        seen.push((
            "after_db_release_memory",
            memory_now(),
            cache_used_bytes(&conn),
        ));
        let call = allocator_release();
        seen.push((call, memory_now(), cache_used_bytes(&conn)));
        conn.execute_batch("PRAGMA shrink_memory").unwrap();
        allocator_release();
        seen.push((
            "after_shrink_memory_and_release",
            memory_now(),
            cache_used_bytes(&conn),
        ));
        for (point, memory, used) in seen {
            println!("MEASURE {point} {memory} cache_used_kib={}", used / 1024);
        }
        assert!(
            used_inside > 256 * 1024 * 1024,
            "the raised cache held too little to measure: {used_inside}"
        );
    }

    /// The authorizer's verdict on one statement SQLite prepares.
    type Verdict = unsafe extern "C" fn(
        *mut c_void,
        c_int,
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
    ) -> c_int;

    /// Refuses every `cache_size` pragma, read or set.
    unsafe extern "C" fn deny_cache_size(
        _: *mut c_void,
        action: c_int,
        name: *const c_char,
        _value: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> c_int {
        // SAFETY: SQLite passes the pragma's name as a NUL-ended string.
        deny_pragma(action, unsafe { pragma_name(name) } == Some("cache_size"))
    }

    /// Refuses every `page_size` pragma.
    unsafe extern "C" fn deny_page_size(
        _: *mut c_void,
        action: c_int,
        name: *const c_char,
        _value: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> c_int {
        // SAFETY: SQLite passes the pragma's name as a NUL-ended string.
        deny_pragma(action, unsafe { pragma_name(name) } == Some("page_size"))
    }

    /// Refuses a `cache_size` pragma that sets a value, and lets reads pass.
    unsafe extern "C" fn deny_cache_size_set(
        _: *mut c_void,
        action: c_int,
        name: *const c_char,
        value: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> c_int {
        // SAFETY: SQLite passes the pragma's name as a NUL-ended string.
        let cache = unsafe { pragma_name(name) } == Some("cache_size");
        deny_pragma(action, cache && !value.is_null())
    }

    /// `SQLITE_DENY` for a pragma the verdict names, else `SQLITE_OK`.
    fn deny_pragma(action: c_int, named: bool) -> c_int {
        if action == ffi::SQLITE_PRAGMA && named {
            ffi::SQLITE_DENY
        } else {
            ffi::SQLITE_OK
        }
    }

    /// The pragma name SQLite passed, or `None` for no name.
    ///
    /// # Safety
    /// `name` is null or a NUL-ended string that lives for the call.
    unsafe fn pragma_name<'a>(name: *const c_char) -> Option<&'a str> {
        if name.is_null() {
            return None;
        }
        // SAFETY: the caller's contract.
        unsafe { CStr::from_ptr(name) }.to_str().ok()
    }

    /// Puts `verdict` in charge of what the connection may prepare, or
    /// removes it with `None`.
    fn authorize(conn: &Connection, verdict: Option<Verdict>) {
        // SAFETY: the handle lives as long as the borrow of `conn`; the
        // verdicts read no user data.
        let code =
            unsafe { ffi::sqlite3_set_authorizer(conn.handle(), verdict, std::ptr::null_mut()) };
        assert_eq!(code, ffi::SQLITE_OK);
    }

    /// A size SQLite will not read or change only slows the write: `write`
    /// still runs, at the size in force, and its result comes back.
    #[test]
    fn a_refused_raise_still_runs_the_write_at_the_size_in_force() {
        const RAISED: i64 = 128 * 1024;
        // 2000 pages: a size in pages makes the raise read `page_size`.
        let cases: [(&str, i64, Verdict); 3] = [
            ("the size read refused", -CACHE_KIB, deny_cache_size),
            ("the page size read refused", 2_000, deny_page_size),
            ("the raise refused", -CACHE_KIB, deny_cache_size_set),
        ];
        for (name, base, verdict) in cases {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.pragma_update(None, "cache_size", base).unwrap();
            authorize(&conn, Some(verdict));
            let ran = with_writer_cache(&mut conn, Some(RAISED), |conn| {
                conn.execute_batch("CREATE TABLE t (x)")?;
                Ok::<_, rusqlite::Error>("ran")
            });
            authorize(&conn, None);
            assert_eq!(ran.unwrap(), "ran", "{name}");
            assert_eq!(cache_size(&conn), base, "{name}: after");
        }
    }

    /// A restore SQLite refuses leaves the raised size, and the write's own
    /// result still comes back.
    #[test]
    fn a_refused_restore_keeps_the_write_result() {
        const RAISED: i64 = 128 * 1024;
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "cache_size", -CACHE_KIB).unwrap();
        let ran = with_writer_cache(&mut conn, Some(RAISED), |conn| {
            authorize(conn, Some(deny_cache_size_set));
            Ok::<_, Refused>("ran")
        });
        authorize(&conn, None);
        assert_eq!(ran.unwrap(), "ran");
        assert_eq!(cache_size(&conn), -RAISED);
    }

    /// No size to raise to leaves any size in force, the small SQLite
    /// default too.
    #[test]
    fn no_apply_size_changes_nothing() {
        let cases = [
            ("the usual size", -CACHE_KIB),
            ("the SQLite default", -2_000),
        ];
        for (name, base) in cases {
            let mut conn = Connection::open_in_memory().unwrap();
            conn.pragma_update(None, "cache_size", base).unwrap();
            let inside =
                with_writer_cache(&mut conn, None, |conn| Ok::<_, Refused>(cache_size(conn)))
                    .unwrap();
            assert_eq!((inside, cache_size(&conn)), (base, base), "{name}");
        }
    }
}
