//! What the process table says of one process and of one process group. It reads only and
//! sends no signal.
//!
//! [`ProcTable`] is the seam: [`RealProcTable`] reads macOS's table, and tests give a fake.
//! On any other system the real table answers every question with an error, so a caller that
//! keeps a hold on an error keeps every hold there.

/// A reading of the process table.
pub(crate) trait ProcTable {
    /// The start time of process `pid` in microseconds since the epoch, or `None` when no
    /// process has that id. A zombie that is not yet reaped still has its start time.
    fn start_time(&self, pid: u32) -> Result<Option<u64>, String>;

    /// The ids of the processes in process group `pgid`; empty when the group has no member.
    fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String>;

    /// Whether this system has a reader at all. Without one every read is an error that says
    /// nothing about any process.
    fn has_reader(&self) -> bool {
        true
    }
}

/// This machine's process table.
pub(crate) struct RealProcTable;

/// How many pids the first group read makes room for; each retry makes four times more room.
#[cfg(target_os = "macos")]
const GROUP_ROOM: usize = 64;

/// How many group reads are tried before a group still filling the room counts as unreadable.
#[cfg(target_os = "macos")]
const GROUP_TRIES: u32 = 4;

#[cfg(target_os = "macos")]
impl ProcTable for RealProcTable {
    fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
        let id = i32::try_from(pid).map_err(|_| format!("pid {pid} is out of range"))?;
        let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>())
            .map_err(|_| "the process record is too large to read".to_owned())?;
        // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of integers and byte
        // arrays; proc_pidinfo fills at most `size` bytes.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        // SAFETY: errno is this thread's own; cleared, a failed call cannot carry a stale value.
        unsafe { *libc::__error() = 0 };
        // SAFETY: the buffer is live, writable and exactly `size` bytes long. The argument 1
        // asks the kernel to answer for a zombie too, so an unreaped process never reads as gone.
        let got = unsafe {
            libc::proc_pidinfo(id, libc::PROC_PIDTBSDINFO, 1, (&raw mut info).cast(), size)
        };
        if got == size {
            let micros = info.pbi_start_tvsec.saturating_mul(1_000_000);
            return Ok(Some(micros.saturating_add(info.pbi_start_tvusec)));
        }
        let errno = last_errno();
        if got <= 0 && errno == libc::ESRCH {
            return Ok(None);
        }
        Err(format!(
            "proc_pidinfo of pid {pid} failed (returned {got}, errno {errno})"
        ))
    }

    fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String> {
        let group = i32::try_from(pgid)
            .ok()
            .filter(|g| *g > 0)
            .ok_or_else(|| format!("process group {pgid} is out of range"))?;
        let mut room = GROUP_ROOM;
        for _ in 0..GROUP_TRIES {
            let mut buf: Vec<libc::pid_t> = vec![0; room];
            // The call takes its buffer size in bytes and returns a count of pids.
            let bytes = room
                .checked_mul(std::mem::size_of::<libc::pid_t>())
                .and_then(|b| libc::c_int::try_from(b).ok())
                .ok_or_else(|| format!("process group {pgid} is too large to read"))?;
            // SAFETY: errno is this thread's own; cleared, it lets a 0 return tell a failed read.
            unsafe { *libc::__error() = 0 };
            // SAFETY: the buffer is live, writable and exactly `bytes` long.
            let wrote = unsafe { libc::proc_listpgrppids(group, buf.as_mut_ptr().cast(), bytes) };
            let errno = last_errno();
            if wrote < 0 || (wrote == 0 && errno != 0 && errno != libc::ESRCH) {
                return Err(format!(
                    "proc_listpgrppids of group {pgid} failed (returned {wrote}, errno {errno})"
                ));
            }
            let count = usize::try_from(wrote).unwrap_or(0);
            if count < room {
                buf.truncate(count);
                return buf
                    .into_iter()
                    .map(|pid| u32::try_from(pid).map_err(|_| format!("bad pid {pid}")))
                    .collect();
            }
            room = room.saturating_mul(4);
        }
        Err(format!(
            "process group {pgid} still filled the room after {GROUP_TRIES} reads"
        ))
    }
}

#[cfg(not(target_os = "macos"))]
impl ProcTable for RealProcTable {
    fn start_time(&self, pid: u32) -> Result<Option<u64>, String> {
        Err(format!(
            "this system has no process table reader, so pid {pid} cannot be read"
        ))
    }

    fn group_members(&self, pgid: u32) -> Result<Vec<u32>, String> {
        Err(format!(
            "this system has no process table reader, so group {pgid} cannot be read"
        ))
    }

    fn has_reader(&self) -> bool {
        false
    }
}

/// This thread's errno.
#[cfg(target_os = "macos")]
fn last_errno() -> i32 {
    // SAFETY: errno is this thread's own and always readable.
    unsafe { *libc::__error() }
}
