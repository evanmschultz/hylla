//! This process's own count of bytes written to files, the instrument behind "a read
//! must not write". It covers the whole process, so a caller measures in a process that
//! nothing else is writing from. It lives here because the tests of this crate and of
//! `hylla-mcp` both need the one counter and only this crate holds the system bindings
//! it calls: `hylla-test-support` holds none, and giving it them is a manifest change.
//! No product path reads it.

/// Bytes this process has written to files so far.
#[cfg(target_os = "macos")]
#[must_use]
pub fn logical_bytes_written() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a live buffer of exactly the struct this flavor fills, the
    // call takes it typed as `rusage_info_t *`, and it is read only after success.
    let info = unsafe {
        let status = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast::<libc::rusage_info_t>(),
        );
        assert_eq!(status, 0, "proc_pid_rusage refused");
        info.assume_init()
    };
    info.ri_logical_writes
}

/// Bytes this process has written to files so far.
///
/// `write_bytes` counts pages a write dirtied, so a spill counts though SQLite deletes
/// its temp file straight after. `wchar` is not usable: it counts every `write(2)`, and
/// a runtime waking a thread writes 8 bytes to an eventfd. A file on tmpfs dirties no
/// page this counts, so the control write in a test sees that as a counter standing
/// still and fails.
#[cfg(target_os = "linux")]
#[must_use]
pub fn logical_bytes_written() -> u64 {
    let io = std::fs::read_to_string("/proc/self/io")
        .expect("read /proc/self/io: this kernel keeps no per-process write count");
    file_bytes_written(&io)
}

/// The file write count `/proc/self/io` holds. Refuses to read as zero: a counter
/// holding no such line would pass every limit a test sets.
#[cfg(any(target_os = "linux", test))]
fn file_bytes_written(io: &str) -> u64 {
    io.lines()
        .find_map(|line| line.strip_prefix("write_bytes: "))
        .unwrap_or_else(|| panic!("/proc/self/io holds no write_bytes line: {io:?}"))
        .parse::<u64>()
        .unwrap_or_else(|error| panic!("/proc/self/io write_bytes is no number: {error}: {io:?}"))
}

/// A test on a platform with no such counter is ignored, so this is never reached.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[must_use]
pub fn logical_bytes_written() -> u64 {
    unreachable!("the test is ignored on a platform with no per-process write counter")
}

#[cfg(test)]
mod tests {
    use super::file_bytes_written;

    const REAL: &str = "rchar: 100\nwchar: 200\nsyscr: 3\nsyscw: 4\nread_bytes: 500\n\
                        write_bytes: 4096\ncancelled_write_bytes: 0\n";

    #[test]
    fn the_file_count_is_the_write_bytes_line_and_never_the_syscall_count() {
        assert_eq!(file_bytes_written(REAL), 4096);
    }

    #[test]
    #[should_panic(expected = "no write_bytes line")]
    fn a_reader_holding_only_the_syscall_count_fails_closed() {
        file_bytes_written("rchar: 100\nwchar: 200\ncancelled_write_bytes: 0\n");
    }

    #[test]
    #[should_panic(expected = "no write_bytes line")]
    fn a_reader_holding_nothing_fails_closed() {
        file_bytes_written("");
    }

    #[test]
    #[should_panic(expected = "is no number")]
    fn a_reader_holding_a_bad_number_fails_closed() {
        file_bytes_written("write_bytes: lots\n");
    }
}
