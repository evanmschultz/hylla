//! The phone link's settings.db row, as the cascade the remote server reads.
//!
//! The row is the only source: no file and no environment variable declares a
//! `remote_terminal` key. Only where the data directory lives comes from the
//! environment, because settings.db is inside it.

use camino::Utf8Path;
use hylla_config::{Cascade, Layer, PinnedLeaf};
use hylla_settings::{InvalidPhoneLink, PhoneLink};

/// What a paired phone may always do, whatever `commands` holds: list the
/// desktop's own terminals, watch them, and type into them. None of these
/// starts a process — a PTY the phone did not open is written only by
/// attaching, and an attached PTY's size stays the desktop's — so an empty
/// `commands` is a phone with no shell of its own.
pub const VIEW_AND_TYPE: [&str; 8] = [
    "remote_sessions",
    "remote_pty_attach",
    "terminal_owner",
    "terminal_take",
    "pty_write",
    "pty_resize",
    "plugin:event|listen",
    "plugin:event|unlisten",
];

/// The declaration's cascade. `data_root` is the resolved data directory,
/// where the link keeps its key and paired phones.
///
/// # Errors
/// A row that would not pass [`PhoneLink::validate`]: settings.db can be
/// edited from outside the app, so the refusal is repeated at the point of use.
pub fn cascade(link: &PhoneLink, data_root: &Utf8Path) -> Result<Cascade, Vec<InvalidPhoneLink>> {
    link.validate()?;
    let t = &link.tuning;
    let joined = |items: &[u64]| {
        items
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut commands: Vec<&str> = VIEW_AND_TYPE.to_vec();
    for entry in &link.commands {
        if !commands.contains(&entry.as_str()) {
            commands.push(entry);
        }
    }
    let mut leaves: Vec<(&str, PinnedLeaf)> = vec![
        ("COMMANDS", PinnedLeaf::Str(commands.join(","))),
        ("OSC_SELECTORS", PinnedLeaf::Str(joined(&t.osc_selectors))),
        ("RECORD_BUCKETS", PinnedLeaf::Str(joined(&t.record_buckets))),
    ];
    if link.enabled {
        if let Some(listen) = &link.listen {
            leaves.push(("BIND", PinnedLeaf::Str(listen.trim().to_owned())));
        }
    }
    if !t.origins.is_empty() {
        leaves.push(("ORIGINS", PinnedLeaf::Str(t.origins.join(","))));
    }
    for (key, n) in [
        ("PAIRING_TTL_SECS", t.pairing_ttl_secs),
        ("DEVICE_TTL_SECS", t.device_ttl_secs),
        ("EXPIRY_RECHECK_SECS", t.expiry_recheck_secs),
        ("REPLAY_RING_BYTES", t.replay_ring_bytes),
        ("BROADCAST_CHUNKS", t.broadcast_chunks),
        ("OSC_MAX_BYTES", t.osc_max_bytes),
        ("REPLY_HOLD_MAX", t.reply_hold_max),
        ("TYPING_HOLD_MS", t.typing_hold_ms),
        ("TYPING_WAIT_LIMIT_MS", t.typing_wait_limit_ms),
        ("TYPING_QUEUE_MAX", t.typing_queue_max),
        ("OUTBOUND_FRAMES", t.outbound_frames),
        ("CONCURRENT_CALLS", t.concurrent_calls),
        ("PENDING_HANDSHAKES", t.pending_handshakes),
        ("HANDSHAKES_PER_SOURCE", t.handshakes_per_source),
        ("HANDSHAKE_WINDOW_SECS", t.handshake_window_secs),
        ("FAILED_AUTHS_BEFORE_REVOKE", t.failed_auths_before_revoke),
        ("KEYSTROKE_TICK_MS", t.keystroke_tick_ms),
        ("KEYSTROKE_CHAFF_MIN_MS", t.keystroke_chaff_min_ms),
        ("KEYSTROKE_CHAFF_MAX_MS", t.keystroke_chaff_max_ms),
        ("KEYSTROKE_RECORD_BYTES", t.keystroke_record_bytes),
    ] {
        leaves.push((key, PinnedLeaf::Inferred(n.to_string())));
    }
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_typed_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        PinnedLeaf::Str(data_root.to_string()),
    ))));
    cascade.push(row_layer(leaves));
    Ok(cascade)
}

fn row_layer(leaves: Vec<(&str, PinnedLeaf)>) -> Layer {
    Layer::from_settings_rows(std::iter::once((
        hylla_settings::PHONE_LINK_KEY.to_owned(),
        leaves
            .into_iter()
            .map(|(key, leaf)| (format!("HYLLA_REMOTE_TERMINAL__{key}"), leaf))
            .collect::<Vec<_>>(),
    )))
}

/// The replay ring and broadcast bounds every new terminal is spawned with,
/// taken from the phone-link row. Held apart from the link itself because a
/// terminal opened while the link is off must still be attachable once it is
/// turned on.
#[derive(Default)]
pub struct FanoutBounds(std::sync::RwLock<Cascade>);

impl FanoutBounds {
    /// Follows `link`; `None` (no row) leaves new terminals with no fanout.
    pub fn follow(&self, link: Option<&PhoneLink>) {
        let mut cascade = Cascade::new();
        if let Some(link) = link {
            cascade.push(row_layer(vec![
                (
                    "REPLAY_RING_BYTES",
                    PinnedLeaf::Inferred(link.tuning.replay_ring_bytes.to_string()),
                ),
                (
                    "BROADCAST_CHUNKS",
                    PinnedLeaf::Inferred(link.tuning.broadcast_chunks.to_string()),
                ),
            ]));
        }
        *self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = cascade;
    }

    /// What a spawn reads its fanout from.
    pub fn cascade(&self) -> Cascade {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// The shipped full-app list, declared on, as the remote server reads it.
#[cfg(test)]
pub(crate) fn full_app_declaration() -> Cascade {
    let link = PhoneLink {
        enabled: true,
        listen: Some("127.0.0.1:4960".to_owned()),
        commands: hylla_settings::shipped_full_app_commands().expect("the list parses"),
        ..hylla_settings::shipped_phone_link().expect("the seed parses")
    };
    cascade(&link, Utf8Path::new("/nonexistent/hylla-phone-link-test")).expect("valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::remote;

    fn on(listen: &str) -> PhoneLink {
        PhoneLink {
            enabled: true,
            listen: Some(listen.to_owned()),
            ..hylla_settings::shipped_phone_link().expect("seed parses")
        }
    }

    fn root() -> &'static Utf8Path {
        Utf8Path::new("/nonexistent/hylla-phone-link-test")
    }

    fn commands(cascade: &Cascade) -> String {
        cascade
            .resolve::<String>(remote::COMMANDS_KEY)
            .expect("declared")
            .value
    }

    #[test]
    fn an_empty_command_list_grants_viewing_and_typing_and_nothing_that_starts_a_process() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        assert_eq!(commands(&cascade), VIEW_AND_TYPE.join(","));
        for starts in [
            "pty_open",
            "shell_run_command",
            "shell_bg_spawn",
            "lsp_spawn",
        ] {
            assert!(
                !commands(&cascade).split(',').any(|c| c == starts),
                "{starts}"
            );
        }
    }

    /// "Allow the whole app" is one click, so it must still keep out what no
    /// phone should hold: secrets, closing every terminal, and the desktop's
    /// own controls over the link.
    #[test]
    fn the_full_app_list_keeps_out_secrets_close_all_and_the_links_own_controls() {
        let listed = commands(&full_app_declaration());
        let listed: Vec<&str> = listed.split(',').collect();
        let admits = |cmd: &str| {
            listed.iter().any(|entry| match entry.strip_suffix("|*") {
                Some(prefix) => cmd.strip_prefix(prefix).is_some_and(|r| r.starts_with('|')),
                None => *entry == cmd,
            })
        };
        let kept_out = [
            "secrets_get",
            "secrets_get_all",
            "pty_close_all",
            "pty_detach_all",
            "pty_reap_unclaimed",
            "pty_reattach",
            "open_settings_window",
            "remote_pairing_show",
            "remote_device_revoke",
            "remote_link_rotate",
            "remote_link_settings_show",
            "remote_link_settings_save",
            "remote_set_paused",
            "remote_paused",
            "remote_connections",
            "plugin:process|restart",
        ];
        assert_eq!(
            (
                ["pty_open", "remote_pty_attach", "plugin:event|listen"].map(admits),
                kept_out
                    .iter()
                    .copied()
                    .filter(|c| admits(c))
                    .collect::<Vec<_>>(),
            ),
            ([true, true, true], Vec::<&str>::new())
        );
    }

    #[test]
    fn fanout_bounds_follow_the_row_whether_or_not_the_link_is_on() {
        let bounds = FanoutBounds::default();
        let before = crate::modules::pty::fanout::FanoutLimits::declared(&bounds.cascade());
        bounds.follow(Some(&PhoneLink {
            enabled: false,
            ..on("127.0.0.1:4960")
        }));
        let after = crate::modules::pty::fanout::FanoutLimits::declared(&bounds.cascade())
            .expect("valid")
            .expect("declared");
        assert_eq!(
            (
                before.expect("valid"),
                after.ring_bytes,
                after.broadcast_chunks
            ),
            (None, 262_144, 256)
        );
    }

    #[test]
    fn declared_commands_are_added_once() {
        let link = PhoneLink {
            commands: vec!["pty_open".into(), "pty_write".into()],
            ..on("127.0.0.1:4960")
        };
        let listed = commands(&cascade(&link, root()).expect("valid"));
        assert_eq!(
            listed.split(',').filter(|c| *c == "pty_write").count(),
            1,
            "{listed}"
        );
        assert!(listed.ends_with(",pty_open"), "{listed}");
    }

    #[test]
    fn off_declares_no_bind_even_with_an_address_kept() {
        let link = PhoneLink {
            enabled: false,
            ..on("127.0.0.1:4960")
        };
        let cascade = cascade(&link, root()).expect("valid");
        assert!(cascade
            .resolve_optional::<String>(remote::BIND_KEY)
            .expect("readable")
            .is_none());
        assert_eq!(
            remote::declared_expiry_recheck(&cascade).expect("valid"),
            None
        );
    }

    #[test]
    fn every_network_is_refused_at_the_point_of_use_too() {
        assert!(matches!(
            cascade(&on("[::ffff:0.0.0.0]:4960"), root())
                .expect_err("refused")
                .as_slice(),
            [InvalidPhoneLink::ListenUnspecified { .. }]
        ));
    }

    #[test]
    fn the_shipped_bounds_pass_the_servers_own_checks() {
        let cascade = cascade(&on("127.0.0.1:4960"), root()).expect("valid");
        assert_eq!(
            remote::declared_expiry_recheck(&cascade).expect("valid"),
            Some(std::time::Duration::from_secs(60))
        );
        assert_eq!(
            cascade
                .resolve::<String>(remote::BIND_KEY)
                .expect("declared")
                .value,
            "127.0.0.1:4960"
        );
    }
}
