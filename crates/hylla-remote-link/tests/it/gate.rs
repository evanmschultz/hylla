//! The pre-admission gate on a virtual clock: declared caps, never compiled ones.

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use hylla_remote_link::gate::{GateRefusal, HandshakeGate, HandshakeLimits};

const A: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
const B: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

fn gate(pending: usize, per_source: usize, window: Duration) -> HandshakeGate {
    HandshakeGate::new(HandshakeLimits {
        pending,
        per_source,
        window,
    })
}

#[test]
fn the_n_plus_first_pending_handshake_is_refused_until_one_ends() {
    let g = gate(2, 100, Duration::from_secs(60));
    let now = Instant::now();
    let first = g.enter(A, now).expect("first");
    let _second = g.enter(B, now).expect("second");
    assert_eq!(
        g.enter(A, now).err(),
        Some(GateRefusal::Pending { limit: 2 })
    );
    assert_eq!(g.pending(), 2);
    drop(first);
    assert_eq!(g.pending(), 1);
    assert!(g.enter(A, now).is_ok());
}

#[test]
fn a_source_past_its_declared_handshake_rate_is_refused_until_its_window_passes() {
    let window = Duration::from_secs(10);
    let g = gate(100, 2, window);
    let t0 = Instant::now();
    drop(g.enter(A, t0).expect("1st"));
    drop(g.enter(A, t0 + Duration::from_secs(1)).expect("2nd"));
    assert_eq!(
        g.enter(A, t0 + Duration::from_secs(9)).err(),
        Some(GateRefusal::SourceRate {
            addr: A,
            limit: 2,
            window
        })
    );
    // Another source is not charged for A's attempts.
    assert!(g.enter(B, t0 + Duration::from_secs(9)).is_ok());
    // A refused attempt starts nothing, so the window still ends where it began.
    assert!(g.enter(A, t0 + window).is_ok());
}
