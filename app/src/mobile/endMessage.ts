import type {
  ConnectionError,
  ConnectionErrorKind,
} from "@/lib/remote/connection";
import type { CloseInfo, CloseKind } from "@/lib/remote/frames";

const CLOSE_TITLE: Record<CloseKind, string> = {
  rejected: "Desktop refused this pairing",
  "dead-viewer": "Desktop dropped this phone as unresponsive",
  "operator-busy": "Another device is typing in this session",
  "unknown-session": "Session is no longer shared by the desktop",
  "session-ended": "Session ended on the desktop",
  unsupported: "Desktop rejected a message from this phone",
  normal: "Desktop closed the connection",
  abnormal: "Connection to the desktop was lost",
  other: "Connection closed with an unrecognised code",
};

const ERROR_TITLE: Record<ConnectionErrorKind, string> = {
  "bad-link": "Stored pairing link is invalid",
  "closed-before-auth": "Could not reach the desktop",
  // Always paired with a 4000 close, whose title is the same refusal.
  rejected: CLOSE_TITLE.rejected,
  protocol: "Desktop sent something this phone cannot read",
  transport: "Network error talking to the desktop",
  state: "Phone used the connection out of order",
};

export type EndMessage = { title: string; detail: string };

/** A phone-initiated detach carries neither and is not an end to report. */
export function describeEnd(
  info: CloseInfo | null,
  error: ConnectionError | null,
): EndMessage {
  const title =
    error && error.kind !== "rejected"
      ? ERROR_TITLE[error.kind]
      : info
        ? CLOSE_TITLE[info.kind]
        : ERROR_TITLE.transport;
  const parts: string[] = [];
  if (info)
    parts.push(`code ${info.code}${info.reason ? ` (${info.reason})` : ""}`);
  if (error) parts.push(error.message);
  // Server-supplied reason: C0 stripped so it renders as text only.
  const detail = parts.join(": ").replace(/[\x00-\x1f\x7f]/g, " ");
  return { title, detail };
}
