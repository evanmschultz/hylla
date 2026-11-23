//! The reply that hands claimed notices to a client, sent through a writer the test owns. A send
//! the writer reports failed makes exactly that claim's notices uncertain, and leaves a notice
//! the client already settled, or one an earlier claim still holds, as it is. A send the writer
//! accepts changes nothing, whether or not anyone reads it: the claim stays, and only its own
//! expiry settles it. Nothing is handed out again either way.

use std::sync::{Arc, Mutex};

use super::admission_tests::Harness;
use super::*;

/// A connection's writer that keeps every byte it accepts, and refuses a notices reply when told
/// to, as a socket whose write the OS reports failed.
#[derive(Clone, Default)]
struct OwnedWriter {
    fail_notices: bool,
    accepted: Arc<Mutex<Vec<u8>>>,
}

impl Write for OwnedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.fail_notices && String::from_utf8_lossy(buf).contains(r#""reply":"notices""#) {
            return Err(io::Error::new(
                ErrorKind::BrokenPipe,
                "the test writer refused the notices reply",
            ));
        }
        self.accepted.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn conn(writer: &OwnedWriter) -> Conn {
    Conn {
        out: Box::new(writer.clone()),
        peer_uid: effective_uid(),
        peer_pid: None,
    }
}

fn claim_op(h: &Harness) -> Op {
    claim_op_as(h, "ada")
}

fn claim_op_as(h: &Harness, holder: &str) -> Op {
    Op::NoticesClaim {
        credential: h.creds[holder].clone(),
        holder: holder.into(),
    }
}

/// The notice of run `id` of `kind`, as the outbox keeps it.
fn notice(h: &Harness, id: RunId, kind: EventKind) -> Record {
    let service = h.service.as_ref().unwrap();
    let inner = service.shared.lock();
    inner.outbox.record(id, kind).unwrap().unwrap()
}

/// Claims through the real socket and returns the notices handed out.
fn claim(h: &Harness) -> Vec<Record> {
    claim_as(h, "ada")
}

fn claim_as(h: &Harness, holder: &str) -> Vec<Record> {
    match h.client().call(&claim_op_as(h, holder)).unwrap() {
        Reply::Notices { records } => records,
        other => panic!("not notices: {other:?}"),
    }
}

fn unsent_lines(h: &Harness) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == "notices-unsent")
        .collect()
}

#[test]
fn a_failed_claim_reply_makes_only_that_claim_uncertain() {
    let h = Harness::start(&["ada", "bo"]);
    let shared = Arc::clone(&h.service.as_ref().unwrap().shared);

    // The run's submitted notice is claimed and delivered over the real socket.
    let id = h.submit("ada", "k1");
    let handed = claim(&h);
    assert_eq!(handed.len(), 1, "{handed:?}");
    let ack = Op::NoticeAck {
        credential: h.creds["ada"].clone(),
        event: handed[0].event.id.clone(),
        holder: "ada".into(),
        item: "entry-1".into(),
    };
    assert!(matches!(
        h.client().call(&ack).unwrap(),
        Reply::NoticeSettled { .. }
    ));

    // Another holder's run, one at a time per holder: its submitted notice is claimed by an
    // earlier claim and left unsettled.
    let other = h.submit("bo", "k1");
    let earlier = claim_as(&h, "bo");
    assert_eq!(earlier.len(), 1, "{earlier:?}");
    let earlier = notice(&h, other, EventKind::Submitted);
    assert!(
        matches!(earlier.delivery, Delivery::Claimed { .. }),
        "{:?}",
        earlier.delivery
    );

    // The first run ends; its ended notice is claimed, and the reply carrying it fails to send.
    assert!(h.wait_starts(1).contains(&id));
    h.runner.finish(id);
    assert!(matches!(h.wait("ada", id), Reply::End { .. }));
    let writer = OwnedWriter {
        fail_notices: true,
        ..OwnedWriter::default()
    };
    let sent = handle(&shared, &mut conn(&writer), claim_op(&h));
    assert!(sent.is_err(), "the failed send must end the connection");
    assert!(writer.accepted.lock().unwrap().is_empty());

    let record = notice(&h, id, EventKind::Ended);
    let Delivery::Uncertain { reason } = &record.delivery else {
        panic!("not uncertain: {:?}", record.delivery);
    };
    assert!(reason.contains("failed to send"), "{reason}");
    assert!(record.claimed && record.maybe_sent);
    assert_eq!(
        notice(&h, id, EventKind::Submitted).delivery,
        Delivery::Delivered {
            item_id: "entry-1".into()
        }
    );
    assert_eq!(
        notice(&h, other, EventKind::Submitted).delivery,
        earlier.delivery,
        "a notice of an earlier claim stays as that claim left it"
    );
    let lines = unsent_lines(&h);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["events"], json!([record.event.id.to_string()]));

    // Nothing is handed out again, and a report from the client still finds the notice.
    assert!(claim(&h).is_empty());
    let late = Op::NoticeAck {
        credential: h.creds["ada"].clone(),
        event: record.event.id.clone(),
        holder: "ada".into(),
        item: "entry-2".into(),
    };
    assert!(matches!(
        h.client().call(&late).unwrap(),
        Reply::NoticeSettled { .. }
    ));
}

#[test]
fn a_claim_reply_the_writer_accepts_keeps_its_claim() {
    let h = Harness::start(&["ada"]);
    let shared = Arc::clone(&h.service.as_ref().unwrap().shared);
    let id = h.submit("ada", "k1");

    // Accepted by the writer and never read by anyone: nothing shows the client lacks it.
    let writer = OwnedWriter::default();
    handle(&shared, &mut conn(&writer), claim_op(&h)).unwrap();
    let wrote = String::from_utf8(writer.accepted.lock().unwrap().clone()).unwrap();
    let record = notice(&h, id, EventKind::Submitted);
    assert!(wrote.contains(&record.event.id.to_string()), "{wrote}");
    assert!(
        matches!(record.delivery, Delivery::Claimed { .. }),
        "{:?}",
        record.delivery
    );
    assert!(unsent_lines(&h).is_empty());
    assert!(claim(&h).is_empty());
}
