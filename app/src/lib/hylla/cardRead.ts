import { cardReadApart } from "./history";
import { httpRequest, type Transport, watchedTauriInvoke } from "./transport";
import type { KanbanCardRead } from "./types";

/** A whole card read, and when the call behind it ends either way. */
export interface WatchedCardRead {
  read: Promise<KanbanCardRead>;
  /** Resolves, never rejects, once the call itself has ended. */
  settled: Promise<void>;
}

/**
 * One card read whole over `transport`. Over HTTP the deadline aborts the
 * request, so the call ends with the read; over IPC the deadline only stops
 * the wait, and `settled` waits for the `invoke` itself.
 */
export function watchedCardRead(
  transport: Transport,
  cardId: string,
): WatchedCardRead {
  const call =
    transport.kind === "tauri"
      ? watchedTauriInvoke<KanbanCardRead>("hylla_kanban_card", { cardId })
      : httpCall(
          httpRequest<KanbanCardRead>(transport.baseUrl, "/kanban_card", {
            query: { id: cardId },
          }),
        );
  return {
    read: call.answer.then(cardReadApart),
    settled: call.settled.then(() => {}),
  };
}

function httpCall<T>(answer: Promise<T>) {
  return {
    answer,
    settled: answer.then(
      () => {},
      () => {},
    ),
  };
}
