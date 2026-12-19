//! Read-only facts about one process from the kernel's process table: what a caller needs to
//! tell that a pid still names the process it once saw.

use std::io;

/// What the process table says of one pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcInfo {
    pub ppid: i32,
    pub pgid: i32,
    pub status: u32,
    /// Microseconds since the epoch.
    pub start: u64,
}

/// The calling thread's last OS error number, `EIO` when it carries none.
pub fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// What the process table says of `pid`, through `proc_pidinfo(PROC_PIDTBSDINFO)`. It reads only.
pub fn read_proc_info(pid: i32) -> Result<ProcInfo, i32> {
    let size =
        libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).map_err(|_| libc::EIO)?;
    // SAFETY: an all-zero proc_bsdinfo is a valid value of a C struct of integers and byte
    // arrays; proc_pidinfo fills at most `size` bytes.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: errno is this thread's own; cleared, a failed call cannot carry a stale value.
    unsafe { *libc::__error() = 0 };
    // SAFETY: the buffer is live, writable and exactly `size` bytes long. The argument 1 asks
    // the kernel to answer for a zombie too; with 0 it answers ESRCH for one, so an unreaped
    // leader or a zombie group member would read as gone.
    let got =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 1, (&raw mut info).cast(), size) };
    if got != size {
        let e = errno();
        return Err(if got <= 0 && e != 0 { e } else { libc::EIO });
    }
    Ok(ProcInfo {
        ppid: i32::try_from(info.pbi_ppid).map_err(|_| libc::EIO)?,
        pgid: i32::try_from(info.pbi_pgid).map_err(|_| libc::EIO)?,
        status: info.pbi_status,
        start: info
            .pbi_start_tvsec
            .saturating_mul(1_000_000)
            .saturating_add(info.pbi_start_tvusec),
    })
}

/// The start time of process `pid` as `proc_pidinfo` gives it, in microseconds since the epoch:
/// the same reading a child's spawn record takes, so a caller can name a process it did not spawn
/// through this module. It reads only and sends no signal.
pub fn process_start_time(pid: i32) -> Result<u64, String> {
    read_proc_info(pid)
        .map(|info| info.start)
        .map_err(|errno| format!("proc_pidinfo of pid {pid} failed (errno {errno})"))
}
