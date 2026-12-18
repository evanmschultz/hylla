//! LAN access to this desktop's terminals: OFF unless a bind is declared, and
//! every connection completes a Noise handshake against the link store — a
//! one-time pairing offer or an enrolled phone — before any session surface
//! answers it; everything after travels sealed.

mod auth;
mod awake;
mod link;
#[cfg(all(test, unix))]
mod link_contract;
mod link_store;
mod pairing;
mod presence;
mod removed;
mod requests;
mod rpc;
mod server;
mod share;
mod terminal;
#[cfg(test)]
pub(crate) mod testing;

#[cfg(test)]
pub(crate) use auth::AUTH_TIMEOUT;
pub use link_store::{Device, LinkStore, LinkStoreError, LinkTtls, Offer, DEVICE_TTL_KEY};
pub use pairing::{
    AutoRevoked, CameraQr, DeviceFault, FaultKind, PairedDevice, Pairing, PairingError,
};
pub use presence::{live as live_connections, on_change as on_connections_change, LiveConnection};
pub use removed::RemovedBook;
pub use requests::{
    decide as decide_pair_request, on_change as on_pair_requests_change, waiting as pair_requests,
    Decided as PairDecided, NotWaiting, PairRequest,
};
#[cfg(all(test, unix))]
pub(crate) use rpc::phone_call;
pub(crate) use rpc::terminal_ended;
pub use rpc::{COMMANDS_KEY, CONCURRENT_CALLS_KEY, OUTBOUND_FRAMES_KEY};
#[cfg(test)]
pub(crate) use server::ParkSeen;
pub use server::{
    declared_expiry_recheck, start_if_declared, start_unbound_if_declared, RemoteError,
    RemoteServer, ALSO_BIND_KEY, BIND_KEY, EXPIRY_RECHECK_KEY, FAILED_AUTHS_KEY,
    HANDSHAKES_PER_SOURCE_KEY, HANDSHAKE_WINDOW_SECS_KEY, KEYSTROKE_CHAFF_MAX_KEY,
    KEYSTROKE_CHAFF_MIN_KEY, KEYSTROKE_RECORD_KEY, KEYSTROKE_TICK_KEY, ORIGINS_KEY,
    PENDING_HANDSHAKES_KEY, RECORD_BUCKETS_KEY,
};
pub(crate) use share::{
    desktop_resize_held, is_interaction, opened_locally, restore_owner as restore_terminal_owner,
    typed_locally,
};
#[cfg(test)]
pub(crate) use share::{forget_control, holder_of as control_of, phone_attached};
pub use share::{
    on_owner_change as on_terminal_owner_change, owner_of as terminal_owner, take as terminal_take,
    Holder, Ownership, REPAINT_HOLD_KEY, REPAINT_WAIT_LIMIT_KEY, TYPING_HOLD_KEY,
    TYPING_QUEUE_MAX_KEY, TYPING_WAIT_LIMIT_KEY,
};

/// A handle over no window, so a test serves real calls without a display.
#[cfg(test)]
pub(crate) fn mock_app_handle() -> tauri::AppHandle<tauri::test::MockRuntime> {
    tauri::test::mock_app().handle().clone()
}

/// Records log lines per emitting thread, so a test under a shared-process
/// runner only ever reads the lines its own synchronous calls produced.
#[cfg(test)]
pub(crate) mod log_capture {
    use std::sync::{Mutex, OnceLock};
    use std::thread::ThreadId;

    static LINES: Mutex<Vec<(ThreadId, String)>> = Mutex::new(Vec::new());

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, record: &log::Record) {
            let line = format!("{} {}: {}", record.level(), record.target(), record.args());
            LINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((std::thread::current().id(), line));
        }
        fn flush(&self) {}
    }

    pub(crate) fn install() {
        static ONCE: OnceLock<bool> = OnceLock::new();
        let installed = *ONCE.get_or_init(|| {
            let ok = log::set_logger(&Capture).is_ok();
            log::set_max_level(log::LevelFilter::Trace);
            ok
        });
        assert!(
            installed,
            "another logger owns this process; nothing is captured"
        );
    }

    /// Every thread's lines that contain `needle`, drained: for a line a
    /// server task logs, which runs on no thread the test owns. The needle
    /// must name something only this test made, such as a device id.
    pub(crate) fn take_containing(needle: &str) -> Vec<String> {
        let mut all = LINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mine, rest): (Vec<_>, Vec<_>) =
            all.drain(..).partition(|(_, line)| line.contains(needle));
        *all = rest;
        mine.into_iter().map(|(_, line)| line).collect()
    }

    /// This thread's lines, drained.
    pub(crate) fn take() -> Vec<String> {
        let me = std::thread::current().id();
        let mut all = LINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (mine, rest): (Vec<_>, Vec<_>) = all.drain(..).partition(|(t, _)| *t == me);
        *all = rest;
        mine.into_iter().map(|(_, line)| line).collect()
    }
}
