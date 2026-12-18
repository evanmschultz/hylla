import { Button } from "@/components/ui/button";
import {
  type LinkedWhat,
  requestQuestion,
  settleQuestion,
  useLinkedQuestion,
} from "@/lib/questionLink";
import {
  requestTerminal,
  settleTerminal,
  useLinkedTerminal,
} from "@/lib/terminalLink";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as React from "react";

/** `EVENT` in `mobile/src-tauri/src/question_link.rs`. */
export const QUESTION_LINK_EVENT = "hylla://question-link";

/** `OpenedLink` in `mobile/src-tauri/src/question_link.rs`. */
export type CameraOffer = {
  kind: "pair";
  handle: string;
  hosts: string[];
  fingerprint: string;
};

type OpenedLink =
  | CameraOffer
  | { kind: "cleared" }
  | { kind: "question"; id: string }
  | { kind: "terminal"; id: number; pid: number }
  | { kind: "unknown" };

function isOpenedLink(v: unknown): v is OpenedLink {
  const l = v as {
    kind?: unknown;
    id?: unknown;
    pid?: unknown;
    handle?: unknown;
    hosts?: unknown;
    fingerprint?: unknown;
  } | null;
  if (typeof l !== "object" || l === null) return false;
  return (
    l.kind === "cleared" ||
    l.kind === "unknown" ||
    (l.kind === "pair" &&
      typeof l.handle === "string" &&
      l.handle.length > 0 &&
      typeof l.fingerprint === "string" &&
      l.fingerprint.length > 0 &&
      Array.isArray(l.hosts) &&
      l.hosts.length > 0 &&
      l.hosts.every((host) => typeof host === "string" && host.length > 0)) ||
    (l.kind === "question" && typeof l.id === "string") ||
    (l.kind === "terminal" && Number.isInteger(l.id) && Number.isInteger(l.pid))
  );
}

export const UNKNOWN_LINK = "That link doesn't open anything in Hylla.";
/** What the band says while `what` waits for the computer. */
export const openingWords = (what: LinkedWhat): string =>
  `Opening the ${what} when your computer connects.`;
export const OPENING = openingWords("question");
export const OPENING_TERMINAL =
  "Opening the terminal when your computer connects.";

/**
 * Takes the links iOS opened the app with and hands a question to the board,
 * or a desktop terminal to the App.
 * The native side holds a link until it is taken, so a cold start's link is
 * read on mount and a warm one on its event; both take through one command, so
 * neither is handled twice.
 */
export function QuestionLinks({
  onPair,
}: {
  onPair?: (link: CameraOffer | null) => void;
} = {}): React.ReactElement | null {
  const [unknown, setUnknown] = React.useState(false);
  const linked = useLinkedQuestion();
  const terminal = useLinkedTerminal();

  React.useEffect(() => {
    let live = true;
    // Serialize takes: a delayed cold reply must not overwrite a warm preview.
    let previous = Promise.resolve();
    const take = () => {
      previous = previous.then(() => {
        if (!live) return;
        return invoke<unknown>("question_link_take").then(
          (link) => {
            if (!live || link === null) return;
            if (!isOpenedLink(link) || link.kind !== "pair") onPair?.(null);
            if (!isOpenedLink(link) || link.kind === "unknown") {
              setUnknown(true);
              return;
            }
            setUnknown(false);
            if (link.kind === "cleared") return;
            if (link.kind === "pair") onPair?.(link);
            else if (link.kind === "terminal")
              requestTerminal(link.id, link.pid);
            else requestQuestion(link.id);
          },
          () => {
            console.error("hylla: reading an opened link failed");
            if (live) setUnknown(true);
          },
        );
      });
    };
    const unlisten = listen(QUESTION_LINK_EVENT, () => {
      if (live) take();
    });
    const takeCold = () => {
      if (live) take();
    };
    void unlisten.then(takeCold, () => {
      console.warn("hylla: cannot subscribe to opened links");
      takeCold();
    });
    return () => {
      live = false;
      void unlisten.then(
        (stop) => stop(),
        () => {},
      );
    };
  }, [onPair]);

  if (unknown) {
    return (
      <Band
        role="alert"
        tone="error"
        text={UNKNOWN_LINK}
        onDismiss={() => setUnknown(false)}
      />
    );
  }
  if (linked !== null) {
    return (
      <Band
        role="status"
        text={openingWords(linked.what)}
        onDismiss={() => settleQuestion(linked)}
      />
    );
  }
  if (terminal !== null) {
    return (
      <Band
        role="status"
        text={OPENING_TERMINAL}
        onDismiss={() => settleTerminal(terminal)}
      />
    );
  }
  return null;
}

function Band({
  role,
  tone,
  text,
  onDismiss,
}: {
  role: "alert" | "status";
  tone?: "error";
  text: string;
  onDismiss: () => void;
}): React.ReactElement {
  return (
    <div
      role={role}
      data-tone={tone}
      data-testid="question-link-band"
      className={`flex shrink-0 items-center gap-2 px-3 py-1 text-body ${
        tone === "error" ? "bg-destructive/15" : "bg-muted"
      }`}
    >
      <span className="min-w-0 flex-1">{text}</span>
      <Button size="touch" variant="outline" onClick={onDismiss}>
        Dismiss
      </Button>
    </div>
  );
}
