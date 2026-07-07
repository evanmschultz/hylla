import { API_BASE } from "../api/client";
import type { IngestStatus } from "../api/types";

/** Callbacks a `subscribeIngestEvents` caller supplies. */
export interface IngestEventHandlers {
  /** Fired for every parsed `IngestStatus` payload the stream emits. */
  onStatus: (status: IngestStatus) => void;
  /** Fired once, terminally, on any failure this stream cannot recover
   * from: a malformed payload, a devserver-reported error, or a raw
   * connection error. Always followed by the stream closing. */
  onError: (message: string) => void;
}

/**
 * Subscribes to `GET /ingest/{runId}/events`
 * (`crates/hylla-fe-api/src/bin/devserver.rs`'s `ingest_events` SSE route)
 * via the browser's native `EventSource`, and returns an unsubscribe
 * function.
 *
 * The devserver polls `FeApi::ingest_status` every 200ms and emits one SSE
 * `data:` frame per poll until a terminal (`Completed`/`Failed`) state,
 * then closes — so a caller here may see anywhere from one (the run was
 * already terminal by the time the stream opened, since
 * `LiveFeApi::ingest_start` currently runs the whole ingest synchronously
 * before returning a run id) up to several `Running` frames before the
 * terminal one.
 *
 * Two devserver-side degradations this function must NOT crash on:
 *  - `IngestStatus::Failed(String)` cannot round-trip through
 *    `serde_json`'s internally-tagged-enum serializer (a bare-string
 *    newtype payload can't merge with the `state` tag field), so a failed
 *    run's terminal frame is an EMPTY `data:` payload
 *    (`ingest_events`'s `.unwrap_or_default()`), not a parseable
 *    `{"state":"failed",...}` object.
 *  - A `FeApi::ingest_status` lookup failure (e.g. an unknown run id) is
 *    sent as a named `event: error` SSE frame; native `EventSource`
 *    dispatches ANY server-declared event name (including `"error"`)
 *    through the same `addEventListener("error", ...)` path a genuine
 *    connection failure uses, so both are handled in one listener below.
 */
export function subscribeIngestEvents(
  runId: string,
  handlers: IngestEventHandlers,
): () => void {
  const source = new EventSource(
    `${API_BASE}/ingest/${encodeURIComponent(runId)}/events`,
  );

  source.onmessage = (event: MessageEvent<string>) => {
    if (event.data === "") {
      handlers.onError(
        "ingest run failed (the devserver could not report the failure detail — see subscribeIngestEvents's doc)",
      );
      source.close();
      return;
    }
    let status: IngestStatus;
    try {
      status = JSON.parse(event.data) as IngestStatus;
    } catch (cause) {
      handlers.onError(
        `could not parse ingest event: ${cause instanceof Error ? cause.message : String(cause)}`,
      );
      source.close();
      return;
    }
    handlers.onStatus(status);
    if (status.state === "completed" || status.state === "failed") {
      source.close();
    }
  };

  source.addEventListener("error", (event) => {
    const data = (event as MessageEvent<string | undefined>).data;
    handlers.onError(
      data && data !== "" ? data : "ingest event stream connection error",
    );
    source.close();
  });

  return () => source.close();
}
