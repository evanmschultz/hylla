//! Caller-driven provider wire fixture. Vectors do not prove model semantics.

use super::{
    EmbeddingsCall, EmbeddingsReply, decode_embeddings, encode_embeddings, read_request,
    reason_phrase,
};
use std::io::{self, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Default)]
struct State {
    stopped: bool,
    socket: Option<TcpStream>,
    requests: Vec<EmbeddingsCall>,
    pending: bool,
    reply: Option<EmbeddingsReply>,
    #[cfg(test)]
    response_header_written: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Owns a serial embedding endpoint and joins its worker on drop.
/// No caller code runs on the worker. Dropping the server cancels all I/O and holds.
pub struct GatedEmbeddingsServer {
    url: String,
    shared: Arc<Shared>,
    arrivals: mpsc::Receiver<HeldEmbeddingsCall>,
    worker: Option<JoinHandle<()>>,
}

impl GatedEmbeddingsServer {
    /// Binds an ephemeral loopback port and starts the owned worker.
    pub fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}", listener.local_addr()?);
        let shared = Arc::new(Shared::default());
        let state = Arc::clone(&shared);
        let (tx, arrivals) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("gated-embeddings".into())
            .spawn(move || run(listener, state, tx))?;
        Ok(Self {
            url,
            shared,
            arrivals,
            worker: Some(worker),
        })
    }

    /// Base HTTP URL; append `/v1` for an OpenAI-compatible client.
    pub fn base_url(&self) -> &str {
        &self.url
    }

    /// A private-log snapshot, including requests still held unanswered.
    pub fn requests(&self) -> Vec<EmbeddingsCall> {
        self.shared.lock().requests.clone()
    }

    /// Waits at most `limit` for the next decoded request and its response gate.
    pub fn next_call(&self, limit: Duration) -> Result<HeldEmbeddingsCall, mpsc::RecvTimeoutError> {
        self.arrivals.recv_timeout(limit)
    }

    /// Observes arrival without consuming the response gate.
    pub fn wait_for_arrivals(&self, count: usize, limit: Duration) -> bool {
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(self.shared.lock(), limit, |state| {
                !state.stopped && state.requests.len() < count
            })
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.requests.len() >= count
    }
}

impl Drop for GatedEmbeddingsServer {
    fn drop(&mut self) {
        {
            let mut state = self.shared.lock();
            state.stopped = true;
            state.pending = false;
            if let Some(socket) = state.socket.take() {
                // Shutdown also interrupts the worker's cloned descriptor during writes.
                let _ = socket.shutdown(Shutdown::Both);
            }
            self.shared.changed.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            // A worker panic must not cause a second panic during caller unwind.
            let _ = worker.join();
        }
    }
}

/// One response permission. Drop cancels this call and permits the next connection.
/// It owns only shared state, never the server or its join handle.
pub struct HeldEmbeddingsCall {
    call: EmbeddingsCall,
    shared: Arc<Shared>,
}

impl HeldEmbeddingsCall {
    /// The decoded request whose arrival has already been logged.
    pub fn call(&self) -> &EmbeddingsCall {
        &self.call
    }

    /// Accepts a response for writing, not a promise that the peer received it.
    /// Fails after server shutdown. Consumes this call's only response permission.
    pub fn respond(self, reply: EmbeddingsReply) -> io::Result<()> {
        let mut state = self.shared.lock();
        if state.stopped || !state.pending || state.requests.len() != self.call.call {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "embedding call cancelled",
            ));
        }
        state.reply = Some(reply);
        state.pending = false;
        self.shared.changed.notify_all();
        Ok(())
    }
}

impl Drop for HeldEmbeddingsCall {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        if state.pending && state.requests.len() == self.call.call {
            state.pending = false;
            if let Some(socket) = &state.socket {
                let _ = socket.shutdown(Shutdown::Both);
            }
            self.shared.changed.notify_all();
        }
    }
}

fn run(listener: TcpListener, shared: Arc<Shared>, arrivals: mpsc::Sender<HeldEmbeddingsCall>) {
    loop {
        if shared.lock().stopped {
            return;
        }
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let _ = shared
                    .changed
                    .wait_timeout_while(shared.lock(), Duration::from_millis(10), |state| {
                        !state.stopped
                    })
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        {
            let mut state = shared.lock();
            if state.stopped {
                return;
            }
            let Ok(socket) = stream.try_clone() else {
                continue;
            };
            state.socket = Some(socket);
            #[cfg(test)]
            shared.changed.notify_all();
        }
        // Registration and the stop check share a lock, before the first read.
        if stream.set_nonblocking(false).is_err() {
            return;
        }
        // A silent connection is answered as an off-route one, and never logged.
        let (line, _, body) = read_request(&stream).unwrap_or_default();
        let mut target = line.split_whitespace();
        let reply = if target.next() != Some("POST") || target.next() != Some("/v1/embeddings") {
            Some(EmbeddingsReply::Status(
                404,
                r#"{"error":{"message":"fixture serves POST /v1/embeddings only"}}"#.into(),
            ))
        } else if let Some((model, inputs)) = decode_embeddings(&body) {
            let mut state = shared.lock();
            if state.stopped {
                return;
            }
            let call = EmbeddingsCall {
                call: state.requests.len() + 1,
                model,
                inputs,
            };
            state.requests.push(call.clone());
            state.pending = true;
            // The unbounded channel send cannot wait for the caller. At most one gate is live.
            let held = HeldEmbeddingsCall {
                call,
                shared: Arc::clone(&shared),
            };
            drop(state);
            if arrivals.send(held).is_err() {
                return;
            }
            shared.changed.notify_all();
            let mut state = shared
                .changed
                .wait_while(shared.lock(), |state| state.pending && !state.stopped)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.stopped {
                return;
            }
            state.reply.take()
        } else {
            Some(EmbeddingsReply::Status(
                400,
                r#"{"error":{"message":"request carried no decodable `input`"}}"#.into(),
            ))
        };
        if let Some(reply) = reply {
            let (status, body) = encode_embeddings(reply);
            let header = format!(
                "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reason_phrase(status),
                body.len(),
            );
            // Peer cancellation is expected. Keep the registered socket until both writes finish.
            if stream.write_all(header.as_bytes()).is_ok() {
                #[cfg(test)]
                {
                    shared.lock().response_header_written = true;
                    shared.changed.notify_all();
                }
                let _ = stream.write_all(body.as_bytes());
            }
        }
        shared.lock().socket = None;
    }
}

#[cfg(test)]
#[path = "gated_embeddings_tests.rs"]
mod tests;
