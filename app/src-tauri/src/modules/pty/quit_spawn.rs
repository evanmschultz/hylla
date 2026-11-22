//! Launch proof for the native quit fixture. Only the WebDriver build includes it.
use std::{
    fs::OpenOptions,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Child,
};

pub const PROOF: &str = "quit-daemon.birth";
pub const ENABLE: &str = "HYLLA_WDIO_QUIT_FIXTURE";

/// The child is still unreaped, so no other instance can have its pid.
pub fn record(child: &Child, dir: &Path) -> io::Result<()> {
    extern "C" {
        static mach_task_self_: libc::mach_port_t;
        fn task_name_for_pid(
            task: libc::mach_port_t,
            pid: i32,
            name: *mut libc::mach_port_t,
        ) -> i32;
        fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> i32;
    }
    // Create once: a second start must invalidate the proof, not replace the first birth.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(PROOF))
        .inspect_err(|_| {
            let _ = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.join("quit-daemon.ambiguous"));
        })?;
    let mut port = 0;
    let mut words = [0u32; 8];
    let mut count = 8;
    // SAFETY: the port and eight-word audit-token buffer are writable for the Mach calls.
    unsafe {
        if task_name_for_pid(mach_task_self_, child.id() as i32, &mut port) != 0 {
            return Err(io::Error::other("child task name unavailable"));
        }
        let rc = libc::task_info(port, 15, words.as_mut_ptr().cast(), &mut count);
        mach_port_deallocate(mach_task_self_, port);
        if rc != 0 || count != 8 || words[5] != child.id() {
            return Err(io::Error::other("child token unavailable"));
        }
    }
    for word in words {
        file.write_all(&word.to_ne_bytes())?;
    }
    Ok(())
}
