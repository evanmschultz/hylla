//! A declared trace must either reach its file or refuse the ingest.

use std::io::Write;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, PoisonError};

use bage::lsp::{RequestTraceEvent, RequestTraceHop, RequestTraceSink};
use camino::Utf8PathBuf;
use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("ingest request trace at {path} failed: {cause}")]
pub struct TraceError {
    pub path: Utf8PathBuf,
    pub kind: TraceFailureKind,
    pub cause: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceFailureKind {
    DestinationExists,
    InvalidPath,
    Open,
    Write,
    Sync,
    ChannelFull,
    ChannelClosed,
    WriterTask,
}

#[derive(Debug, Clone)]
pub struct TraceDeclaration {
    pub path: Utf8PathBuf,
    pub capacity: NonZeroUsize,
}

#[derive(Debug, serde::Serialize)]
struct TraceLine {
    phase: &'static str,
    session: String,
    request_id: Option<u64>,
    method: String,
    path: Option<String>,
    line: Option<u64>,
    character: Option<u64>,
    hop: String,
    observed_at: std::time::SystemTime,
    health: Option<String>,
    quiescent: Option<bool>,
}

#[derive(Clone)]
pub(crate) struct TraceSender {
    sender: mpsc::Sender<TraceLine>,
    failure: Arc<Mutex<Option<TraceError>>>,
    path: Utf8PathBuf,
}

impl TraceSender {
    pub(crate) fn check(&self) -> Result<(), TraceError> {
        match self
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn fail(&self, kind: TraceFailureKind, cause: String) {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(|| TraceError {
                path: self.path.clone(),
                kind,
                cause,
            });
    }

    fn send(&self, line: TraceLine) {
        if let Err(error) = self.sender.try_send(line) {
            let (kind, cause) = match error {
                mpsc::error::TrySendError::Full(_) => (
                    TraceFailureKind::ChannelFull,
                    "bounded trace channel is full",
                ),
                mpsc::error::TrySendError::Closed(_) => {
                    (TraceFailureKind::ChannelClosed, "trace writer is closed")
                }
            };
            self.fail(kind, cause.to_owned());
        }
    }

    pub(crate) fn sink(&self, phase: &'static str) -> Arc<dyn RequestTraceSink> {
        Arc::new(PhaseSink {
            sender: self.clone(),
            phase,
        })
    }
}

struct PhaseSink {
    sender: TraceSender,
    phase: &'static str,
}

impl RequestTraceSink for PhaseSink {
    fn record(&self, event: &RequestTraceEvent) {
        let hop = match event.hop {
            RequestTraceHop::Send => "send".to_owned(),
            RequestTraceHop::Reply => "reply".to_owned(),
            RequestTraceHop::Timeout => "timeout".to_owned(),
            RequestTraceHop::Status => "status".to_owned(),
            RequestTraceHop::Discarded => "discarded".to_owned(),
            ref other => format!("{other:?}"),
        };
        let line = TraceLine {
            phase: self.phase,
            session: event.session.clone(),
            request_id: event.request_id,
            method: event.method.clone(),
            path: event.path.clone(),
            line: event.line,
            character: event.character,
            hop,
            observed_at: event.observed_at,
            health: event.health.clone(),
            quiescent: event.quiescent,
        };
        self.sender.send(line);
    }
}

pub(crate) struct RunTrace {
    sender: Option<TraceSender>,
    writer: Option<TraceWriter>,
}

impl RunTrace {
    pub(crate) fn open(declared: Option<&TraceDeclaration>) -> Result<Self, TraceError> {
        match declared {
            Some(declared) => {
                let (writer, sender) = TraceWriter::open(declared)?;
                Ok(Self {
                    sender: Some(sender),
                    writer: Some(writer),
                })
            }
            None => Ok(Self {
                sender: None,
                writer: None,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn saturated(path: Utf8PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel(1);
        let failure = Arc::new(Mutex::new(None));
        let sender = TraceSender {
            sender,
            failure: Arc::clone(&failure),
            path: path.clone(),
        };
        sender.send(tests::line());
        sender.send(tests::line());
        let writer_path = path.clone();
        let task =
            tokio::task::spawn_blocking(move || write_lines(Vec::new(), receiver, &writer_path));
        Self {
            sender: Some(sender),
            writer: Some(TraceWriter {
                task,
                path,
                failure,
            }),
        }
    }

    pub(crate) fn sink(&self, phase: &'static str) -> Option<Arc<dyn RequestTraceSink>> {
        self.sender.as_ref().map(|sender| sender.sink(phase))
    }

    pub(crate) fn check(&self) -> Result<(), TraceError> {
        self.sender.as_ref().map_or(Ok(()), TraceSender::check)
    }

    pub(crate) async fn finish(&mut self) -> Result<(), TraceError> {
        drop(self.sender.take());
        match self.writer.take() {
            Some(writer) => writer.finish().await,
            None => Ok(()),
        }
    }
}

pub(crate) struct TraceWriter {
    task: tokio::task::JoinHandle<Result<(), TraceError>>,
    path: Utf8PathBuf,
    failure: Arc<Mutex<Option<TraceError>>>,
}

impl TraceWriter {
    pub(crate) fn open(declared: &TraceDeclaration) -> Result<(Self, TraceSender), TraceError> {
        // Existing evidence is never truncated by a retry.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&declared.path)
            .map_err(|error| TraceError {
                path: declared.path.clone(),
                kind: if error.kind() == std::io::ErrorKind::AlreadyExists {
                    TraceFailureKind::DestinationExists
                } else if error.kind() == std::io::ErrorKind::InvalidInput {
                    TraceFailureKind::InvalidPath
                } else {
                    TraceFailureKind::Open
                },
                cause: error.to_string(),
            })?;
        let (sender, receiver) = mpsc::channel(declared.capacity.get());
        let failure = Arc::new(Mutex::new(None));
        let path = declared.path.clone();
        let writer_path = path.clone();
        let writer_failure = Arc::clone(&failure);
        let task = tokio::task::spawn_blocking(move || {
            let result = write_lines(&file, receiver, &writer_path).and_then(|()| {
                file.sync_all().map_err(|error| TraceError {
                    path: writer_path.clone(),
                    kind: TraceFailureKind::Sync,
                    cause: error.to_string(),
                })
            });
            if let Err(error) = &result {
                writer_failure
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_or_insert_with(|| error.clone());
            }
            result
        });
        Ok((
            Self {
                task,
                path: path.clone(),
                failure: Arc::clone(&failure),
            },
            TraceSender {
                sender,
                failure,
                path,
            },
        ))
    }

    pub(crate) async fn finish(self) -> Result<(), TraceError> {
        self.task.await.map_err(|error| TraceError {
            path: self.path,
            kind: TraceFailureKind::WriterTask,
            cause: error.to_string(),
        })??;
        match self
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

fn write_lines(
    file: impl Write,
    mut receiver: mpsc::Receiver<TraceLine>,
    path: &camino::Utf8Path,
) -> Result<(), TraceError> {
    let mut file = std::io::BufWriter::new(file);
    let fail = |error: std::io::Error| TraceError {
        path: path.to_owned(),
        kind: TraceFailureKind::Write,
        cause: error.to_string(),
    };
    while let Some(line) = receiver.blocking_recv() {
        serde_json::to_writer(&mut file, &line).map_err(|error| TraceError {
            path: path.to_owned(),
            kind: TraceFailureKind::Write,
            cause: error.to_string(),
        })?;
        file.write_all(b"\n").map_err(fail)?;
    }
    file.flush().map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn line() -> TraceLine {
        TraceLine {
            phase: "lsp.calls",
            session: "test-session".to_owned(),
            request_id: Some(7),
            method: "textDocument/definition".to_owned(),
            path: Some("file:///fixture/a.go".to_owned()),
            line: Some(2),
            character: Some(9),
            hop: "timeout".to_owned(),
            observed_at: std::time::SystemTime::UNIX_EPOCH,
            health: None,
            quiescent: None,
        }
    }

    #[tokio::test]
    async fn request_trace_run_owner_exposes_declared_sink_and_failure() {
        let dir = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("run.jsonl")).unwrap();
        let declaration = TraceDeclaration {
            path: path.clone(),
            capacity: NonZeroUsize::MIN,
        };
        let mut run = RunTrace::open(Some(&declaration)).expect("declared run");
        assert!(
            run.sink("lsp.start").is_some(),
            "declared run must attach a sink"
        );
        run.check().expect("healthy run");
        run.finish().await.expect("drained");
        let mut disabled = RunTrace::open(None).expect("disabled");
        assert!(disabled.sink("lsp.start").is_none());
        disabled.check().expect("disabled run");
        disabled.finish().await.expect("no writer");
        let mut saturated = RunTrace::saturated(path.clone());
        let error = saturated
            .check()
            .expect_err("full channel must fail before drain");
        assert_eq!(error.path, path);
        saturated.finish().await.expect_err("drain retains failure");
    }

    #[test]
    fn request_trace_writer_coalesces_json_fragments() {
        #[derive(Default)]
        struct CountWrites {
            calls: usize,
            bytes: Vec<u8>,
        }
        impl Write for CountWrites {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.calls += 1;
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (sender, receiver) = mpsc::channel(4);
        for _ in 0..4 {
            sender.try_send(line()).expect("fits");
        }
        drop(sender);
        let mut output = CountWrites::default();
        write_lines(
            &mut output,
            receiver,
            camino::Utf8Path::new("counted.jsonl"),
        )
        .expect("write");
        assert_eq!(
            output.bytes.iter().filter(|byte| **byte == b'\n').count(),
            4
        );
        assert!(
            output.calls <= 4,
            "JSON fragments made {} underlying writes",
            output.calls
        );
    }

    #[tokio::test]
    async fn request_trace_finish_does_not_wait_for_an_idle_captured_sink() {
        let evidence = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(evidence.path().join("held.jsonl")).unwrap();
        let (writer, sender) = TraceWriter::open(&TraceDeclaration {
            path,
            capacity: NonZeroUsize::MIN,
        })
        .expect("writer");
        let held = sender.sink("lsp.start");
        drop(sender);
        let finish = writer.finish();
        tokio::pin!(finish);
        let completed =
            tokio::time::timeout(std::time::Duration::from_millis(50), &mut finish).await;
        // Release the fixture even when the assertion is red, so the runtime can stop.
        drop(held);
        if completed.is_err() {
            (&mut finish).await.expect("released writer drains");
        }
        assert!(
            completed.is_ok(),
            "idle captured sink kept the writer waiting past the bound"
        );
    }

    #[test]
    fn full_channel_refuses_with_its_declared_path() {
        let (sender, _receiver) = mpsc::channel(1);
        let sender = TraceSender {
            sender,
            failure: Arc::new(Mutex::new(None)),
            path: "declared-trace.jsonl".into(),
        };
        sender.sender.try_send(line()).expect("first fits");
        sender.send(line());
        let error = sender.check().expect_err("failure retained");
        assert_eq!(error.path, Utf8PathBuf::from("declared-trace.jsonl"));
    }

    #[tokio::test]
    async fn request_trace_finish_retains_saturation_after_the_writer_drains() {
        let (sender, receiver) = mpsc::channel(1);
        let path = Utf8PathBuf::from("saturated-run.jsonl");
        let failure = Arc::new(Mutex::new(None));
        let sender = TraceSender {
            sender,
            failure: Arc::clone(&failure),
            path: path.clone(),
        };
        sender.send(line());
        sender.send(line());
        let writer_path = path.clone();
        let task =
            tokio::task::spawn_blocking(move || write_lines(Vec::new(), receiver, &writer_path));
        let mut run = RunTrace {
            sender: Some(sender),
            writer: Some(TraceWriter {
                task,
                path: path.clone(),
                failure,
            }),
        };
        let error = run
            .finish()
            .await
            .expect_err("a drained queue does not erase lost events");
        assert_eq!(error.path, path);
        assert_eq!(error.cause, "bounded trace channel is full");
    }

    #[test]
    fn closed_channel_refuses_with_its_declared_path() {
        let (sender, receiver) = mpsc::channel(1);
        let sender = TraceSender {
            sender,
            failure: Arc::new(Mutex::new(None)),
            path: "closed-trace.jsonl".into(),
        };
        drop(receiver);
        sender.send(line());
        let error = sender.check().expect_err("closed writer refuses");
        assert_eq!(error.path, Utf8PathBuf::from("closed-trace.jsonl"));
        assert_eq!(error.cause, "trace writer is closed");
    }

    #[test]
    fn write_failure_names_the_declared_path() {
        struct RefusingWriter;

        impl Write for RefusingWriter {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("declared destination refused write"))
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let (sender, receiver) = mpsc::channel(1);
        sender.try_send(line()).expect("fits");
        drop(sender);
        let path = camino::Utf8Path::new("refusing-trace.jsonl");
        let error = write_lines(RefusingWriter, receiver, path).expect_err("write must fail");
        assert_eq!(error.path, path);
        assert_eq!(error.cause, "declared destination refused write");
    }

    #[test]
    fn flush_failure_names_the_declared_path() {
        struct RefusingFlush;

        impl Write for RefusingFlush {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                Ok(bytes.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("declared destination refused flush"))
            }
        }

        let (sender, receiver) = mpsc::channel(1);
        drop(sender);
        let path = camino::Utf8Path::new("unflushed-trace.jsonl");
        let error = write_lines(RefusingFlush, receiver, path).expect_err("flush must fail");
        assert_eq!(error.path, path);
        assert_eq!(error.cause, "declared destination refused flush");
    }

    #[tokio::test]
    async fn metadata_is_written_as_one_json_line() {
        let dir = tempfile::tempdir().expect("fixture");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("trace.jsonl")).expect("utf8");
        let declared = TraceDeclaration {
            path: path.clone(),
            capacity: NonZeroUsize::MIN,
        };
        let (writer, sender) = TraceWriter::open(&declared).expect("open");
        sender.sender.try_send(line()).expect("fits");
        drop(sender);
        writer.finish().await.expect("drained");
        let bytes = std::fs::read_to_string(path).expect("trace");
        assert_eq!(bytes.lines().count(), 1);
        let value: serde_json::Value = serde_json::from_str(&bytes).expect("JSONL");
        assert_eq!(value["phase"], "lsp.calls");
        assert_eq!(value["session"], "test-session");
        assert_eq!(value["request_id"], 7);
        assert_eq!(value["line"], 2);
        assert_eq!(value["character"], 9);
        assert_eq!(value["hop"], "timeout");
    }

    #[tokio::test]
    async fn existing_trace_is_refused_without_overwrite() {
        let dir = tempfile::tempdir().expect("fixture");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("trace.jsonl")).expect("utf8");
        std::fs::write(&path, "retained evidence").expect("existing evidence");
        let declared = TraceDeclaration {
            path: path.clone(),
            capacity: NonZeroUsize::MIN,
        };
        let error = match TraceWriter::open(&declared) {
            Err(error) => error,
            Ok(_) => panic!("existing evidence was overwritten"),
        };
        assert_eq!(error.path, path);
        assert_eq!(
            std::fs::read_to_string(path).expect("retained"),
            "retained evidence"
        );
    }

    #[tokio::test]
    async fn sender_drop_drains_and_finishes_the_declared_file() {
        let dir = tempfile::tempdir().expect("fixture");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("trace.jsonl")).expect("utf8");
        let declared = TraceDeclaration {
            path: path.clone(),
            capacity: NonZeroUsize::MIN,
        };
        let (writer, sender) = TraceWriter::open(&declared).expect("open");
        sender.check().expect("healthy writer");
        drop(sender);
        writer.finish().await.expect("drained");
        assert_eq!(std::fs::read(path).expect("trace"), b"");
    }
}
