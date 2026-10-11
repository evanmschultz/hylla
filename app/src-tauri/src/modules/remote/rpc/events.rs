//! Desktop events forwarded to a listening phone. Each `listen` is a desktop
//! listener that lives no longer than the connection that asked for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, Event, EventId, EventTarget, Listener, Manager, Runtime};
use tokio::sync::oneshot;

use super::frames::DesktopFrame;
use super::{Args, Outbound, PushError, Reply, Table};

/// Every phone listener on this desktop, whichever connection holds it.
#[derive(Default)]
pub(super) struct Listeners {
    held: Mutex<HashMap<EventId, Held>>,
}

struct Held {
    /// Identifies the connection, and keeps its identity from being reused
    /// while the entry lives.
    owner: Outbound,
    event: String,
    /// Dropping it ends the watcher that would unlisten on disconnect.
    _stop: oneshot::Sender<()>,
}

impl Listeners {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<EventId, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(super) fn live(&self) -> usize {
        self.lock().len()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListenArgs {
    event: String,
    /// Validated as Tauri's shape, then not used: a phone's labels name none of
    /// the desktop's webviews, and a desktop `Event` does not say which target
    /// it was sent to, so only listening to every target can serve it.
    #[allow(dead_code, reason = "read only to refuse a malformed target")]
    target: EventTarget,
    /// The phone's `transformCallback` id; the phone routes EVENT frames by it.
    handler: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UnlistenArgs {
    event: String,
    event_id: EventId,
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    // A second registration on the same app shares the first registry, which
    // is what keeps one connection from unlistening another's listener.
    app.manage(Arc::new(Listeners::default()));
    let listeners = app.state::<Arc<Listeners>>().inner().clone();

    let (on, held) = (app.clone(), listeners.clone());
    table.add("plugin:event|listen", move |args, out| {
        let answer = listen(&on, &held, args, out);
        async move { answer }
    });
    let (on, held) = (app.clone(), listeners);
    table.add("plugin:event|unlisten", move |args, out| {
        let answer = unlisten(&on, &held, args, &out);
        async move { answer }
    });
}

fn json<T: DeserializeOwned>(cmd: &str, args: Args) -> Result<T, String> {
    let Args::Json(map) = args else {
        return Err(format!("{cmd:?} takes JSON args, not a raw body"));
    };
    serde_json::from_value(Value::Object(map)).map_err(|e| format!("{cmd:?} args: {e}"))
}

/// Tauri panics on any other name; refusing here answers the phone instead.
fn valid_name(event: &str) -> Result<(), String> {
    if event
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '/' | ':' | '_'))
    {
        Ok(())
    } else {
        Err(format!(
            "only alphanumeric, '-', '/', ':', '_' are permitted in event names: {event:?}"
        ))
    }
}

fn listen<R: Runtime>(
    app: &AppHandle<R>,
    listeners: &Arc<Listeners>,
    args: Args,
    out: Outbound,
) -> Result<Reply, String> {
    let ListenArgs { event, handler, .. } = json("plugin:event|listen", args)?;
    valid_name(&event)?;
    let (forward, name) = (out.clone(), event.clone());
    let id = app.listen_any(event.clone(), move |emitted| {
        deliver(&forward, handler, &name, &emitted);
    });
    // An agent's signals are changes: a phone that was away for some, as
    // after a relaunch or a dropped link, is told where each agent stands.
    // After the listener exists, so no signal falls between the two.
    if event == crate::modules::pty::AGENT_EVENT {
        crate::modules::pty::tell_agents(out.phone, |now| match serde_json::to_value(&now) {
            Ok(payload) => push_event(&out, handler, &event, id, payload),
            Err(e) => log::warn!(
                "remote rpc: terminal {}'s agent cannot be told: {e}",
                now.id
            ),
        });
    }
    let (stop, stopped) = oneshot::channel();
    listeners.lock().insert(
        id,
        Held {
            owner: out.clone(),
            event,
            _stop: stop,
        },
    );
    // Registered before the watcher starts, so a connection already gone is
    // cleaned up by it rather than missed.
    let (app, listeners) = (app.clone(), listeners.clone());
    tokio::spawn(async move {
        tokio::select! {
            () = out.frames.closed() => {
                // Unlisten before forgetting: an empty registry then means no
                // desktop listener of this connection is left.
                let held = listeners.lock().contains_key(&id);
                if held {
                    app.unlisten(id);
                    listeners.lock().remove(&id);
                }
            }
            _ = stopped => {}
        }
    });
    Ok(Reply::Json(Value::from(id)))
}

fn unlisten<R: Runtime>(
    app: &AppHandle<R>,
    listeners: &Listeners,
    args: Args,
    out: &Outbound,
) -> Result<Reply, String> {
    let UnlistenArgs { event, event_id } = json("plugin:event|unlisten", args)?;
    let mut held = listeners.lock();
    match held.get(&event_id) {
        Some(h) if Arc::ptr_eq(&h.owner.ending, &out.ending) => {
            if h.event != event {
                return Err(format!(
                    "event id {event_id} listens to {:?}, not {event:?}",
                    h.event
                ));
            }
        }
        _ => {
            return Err(format!(
                "event id {event_id} is not a listener this connection holds"
            ))
        }
    }
    held.remove(&event_id);
    drop(held);
    app.unlisten(event_id);
    Ok(Reply::Json(Value::Null))
}

fn deliver(out: &Outbound, handler: u32, event: &str, emitted: &Event) {
    let mut payload = match serde_json::from_str(emitted.payload()) {
        Ok(payload) => payload,
        Err(e) => {
            log::warn!("remote rpc: event {event:?} has a payload that is not JSON: {e}");
            return;
        }
    };
    // Another phone's terminal is a stranger's, its agent included.
    if event == crate::modules::pty::AGENT_EVENT
        && !crate::modules::pty::agent_heard_by(&mut payload, out.phone)
    {
        return;
    }
    push_event(out, handler, event, emitted.id(), payload);
}

/// `id` is the desktop listener's, as Tauri's own event carries it.
fn push_event(out: &Outbound, handler: u32, event: &str, id: EventId, payload: Value) {
    let frame = DesktopFrame::Event {
        handler,
        event: event.to_owned(),
        id,
        payload,
    };
    match out.push(&frame) {
        Ok(()) => {}
        // The watcher unlistens once the connection has finished ending.
        Err(PushError::Closed) => {
            log::debug!("remote rpc: event {event:?} reached a connection that has ended");
        }
        Err(PushError::Unframable(e)) => {
            log::warn!("remote rpc: event {event:?} cannot reach the phone: {e}");
        }
    }
}
