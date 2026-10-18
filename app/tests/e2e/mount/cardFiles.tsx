/**
 * A card's files on the phone, for a spec to drive with a finger in a real
 * browser: a card that scrolls, with the card's own file list; the app's
 * editor stack, where every file opens, with the way through the card's
 * files drawn around it; the app's tab trail and its one left-edge back
 * swipe, the app's own card-file open (`openCardFile`), and the app's tab
 * bar under every screen, as the phone's shell lays it out (`App.tsx`).
 *
 * The phone build's own page needs a paired desktop; here a file's bytes come
 * from tracked fixtures, as a card's link reads them, and the desktop's file
 * read answers the files by name. A trusted file opens at once, as the card's
 * open does; asking first, and what the card hands the open, are the card's,
 * held by `KanbanCardDetail.phoneFiles.test.tsx`.
 *
 * Served by Vite as source, as `phoneFiles.tsx` is.
 */
import { openCardFile } from "@/app/openCardFile";
import { useTabTrail } from "@/app/tabTrail";
import {
  AttachmentContext,
  AttachmentList,
  type AttachmentStore,
} from "@/features/kanban/Attachments";
import { everyFile, filesAsListed } from "@/features/kanban/cardFiles";
import { useBackSwipe } from "@/lib/back";
import type { KanbanAttachment } from "@/lib/hylla";
import { cn, isMarkdownPath } from "@/lib/utils";
import { EditorStack } from "@/modules/editor/EditorStack";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import { MarkdownStack } from "@/modules/markdown/MarkdownStack";
import { DEFAULT_PHONE_CONTEXT, PHONE_BARS } from "@/modules/phoneNav/bar";
import { PhoneTabBar } from "@/modules/phoneNav/PhoneTabBar";
import type { Tab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { fixture, tallPicture } from "./phoneFiles";

declare global {
  interface Window {
    /** What the card was asked to do, in order. */
    __cardFiles: string[];
    /**
     * Under a held turn, the desktop's answer to the turn waiting, now; a turn
     * already over (back ended it) opens nothing.
     */
    __answerTurn?: () => void;
  }
}

type Invoke = (cmd: string, args?: unknown) => Promise<unknown>;

const ROOT = "/card";
const NOTES = "notes.txt";
const NOTES_TEXT =
  "Things to check on the phone\n\n1. The picture zooms.\n2. The PDF pages.\n3. This text opens.\n";
const PLAN_TEXT =
  "# The viewer plan\n\nThe viewer fills the screen. A tap shows the controls.\n\n## Find\n\nFind marks every hit in the viewer and counts them.\n";
const CODE_TEXT =
  'export function viewer(name: string): string {\n  // The viewer opens every file the card lists.\n  return "viewer " + name;\n}\n';

/**
 * Longer than any screen, with the one "zebra" on the very last line: Find
 * brings that hit to the end of the file, where the bar floats over it.
 */
const LONG_CODE = `${Array.from(
  { length: 120 },
  (_, i) => `const line${i + 1} = ${i + 1};`,
).join("\n")}\n// The last line names a zebra.`;
const LONG_MARKDOWN = `# A long plan\n\n${Array.from(
  { length: 60 },
  (_, i) => `Paragraph ${i + 1} of the plan, long enough to wrap.`,
).join("\n\n")}\n\nThe last paragraph names a zebra.\n`;

/** What the desktop's file read answers for a card file by its name. */
function desktopText(path: string): string | null {
  if (path.endsWith("/long.ts")) return LONG_CODE;
  if (path.endsWith("/long.md")) return LONG_MARKDOWN;
  if (path.endsWith(".txt")) return NOTES_TEXT;
  if (path.endsWith(".md")) return PLAN_TEXT;
  if (path.endsWith(".ts")) return CODE_TEXT;
  return null;
}

function attachment(name: string, mediaType: string): KanbanAttachment {
  return {
    attachment_id: `att-${name}`,
    file_name: name,
    size: 1,
    sha256: "a".repeat(64),
    media_type: mediaType,
    author: "orchestrator",
    added_at: "2026-10-16T12:00:00Z",
  };
}

type CardFile = { a: KanbanAttachment; read: () => Promise<ArrayBuffer> };

const pdf = (name: string): CardFile => ({
  a: attachment(name, "application/pdf"),
  read: fixture("twelve-pages.pdf"),
});
const text = (name: string): CardFile => ({
  a: attachment(name, "text/plain"),
  read: async () => new TextEncoder().encode(NOTES_TEXT).buffer,
});
const png = (name: string): CardFile => ({
  a: attachment(name, "image/png"),
  read: tallPicture,
});
const doc = (name: string, body: string): CardFile => ({
  a: attachment(name, "text/plain"),
  read: async () => new TextEncoder().encode(body).buffer,
});

/**
 * Which card the spec drives: the three kinds, one file, ten mixed, the
 * four DL-677 names (a picture, a PDF, a Markdown file and a code file), or
 * files longer than the screen whose last line holds a hit.
 */
export type CardSet = "three" | "one" | "ten" | "four" | "long";

const SETS: Record<CardSet, CardFile[]> = {
  // Added in this order; the card lists its pictures first.
  three: [pdf("twelve-pages.pdf"), text(NOTES), png("tall-picture.png")],
  four: [
    pdf("twelve-pages.pdf"),
    doc("plan.md", PLAN_TEXT),
    doc("viewer.ts", CODE_TEXT),
    png("tall-picture.png"),
  ],
  one: [png("tall-picture.png")],
  long: [
    doc("long.ts", LONG_CODE),
    doc("long.md", LONG_MARKDOWN),
    pdf("twelve-pages.pdf"),
  ],
  ten: [
    pdf("twelve-pages.pdf"),
    text(NOTES),
    png("tall-picture.png"),
    text("todo.txt"),
    pdf("spec-b.pdf"),
    png("shot-b.png"),
    text("log.txt"),
    pdf("spec-c.pdf"),
    png("shot-c.png"),
    text("readme.txt"),
  ],
};

let FILES: CardFile[] = SETS.three;
/**
 * How long a turn waits before its file opens, as the card's open waits on
 * the desktop's word that the file is trusted, over the phone's link.
 * `"held"`: until the spec answers it (`window.__answerTurn`), so a step made
 * while it waits never races a clock on a loaded machine.
 */
export type TurnWait = number | "held";
let TURN_MS: TurnWait = 0;

const readOf = (a: KanbanAttachment) =>
  FILES.find((f) => f.a.attachment_id === a.attachment_id)?.read ??
  (() => Promise.reject(new Error(`no fixture for ${a.file_name}`)));

/** The desktop's file read: the notes are text, every other file binary. */
function answerDesktopFiles(): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const rest = internals.invoke;
  internals.invoke = async (cmd, args) => {
    const path = String((args as { path?: unknown } | undefined)?.path);
    if (cmd !== "fs_read_file" || !path.startsWith(`${ROOT}/`)) {
      return rest(cmd, args);
    }
    const content = desktopText(path);
    return content !== null
      ? {
          kind: "text",
          content,
          size: content.length,
          mtime: 0,
          version: "v1",
        }
      : { kind: "binary", size: 1 };
  };
}

const store: AttachmentStore = {
  url: async (a) => URL.createObjectURL(new Blob([await readOf(a)()])),
  facts: async () => {
    throw new Error("the mount opens a trusted file at once");
  },
  decide: async () => {
    throw new Error("the mount opens a trusted file at once");
  },
  dispose: () => {},
};

const CARD_TAB = 1;

/** The card's thread above its files, so the card scrolls before them. */
const COMMENTS = Array.from(
  { length: 14 },
  (_, i) =>
    `Comment ${i + 1}: a line of the card's thread, so the card scrolls before its files.`,
);
/** And under them. */
const REPLIES = Array.from(
  { length: 6 },
  (_, i) => `Reply ${i + 1}: more of the thread under the files.`,
);

function Phone() {
  useBackSwipe(true);
  const card = useRef<HTMLDivElement>(null);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const held = useRef(tabs);
  held.current = tabs;
  const [active, setActive] = useState(CARD_TAB);
  // The card's one open at a time: a turn made while another waits takes its
  // place, and that one is over.
  const waiting = useRef<{ timer: number | null; over: () => void } | null>(
    null,
  );
  const trail = useTabTrail(
    active,
    setActive,
    (id) => id === CARD_TAB || held.current.some((t) => t.id === id),
  );
  // As the app does (`App.tsx` handleOpenFile): Markdown in its rendered
  // view, every other file in the editor.
  const openTab = (path: string) => {
    const kind = isMarkdownPath(path) ? "markdown" : "editor";
    const open = held.current.find(
      (t) => t.kind === kind && "path" in t && t.path === path,
    );
    const id = open?.id ?? held.current.length + 2;
    if (open === undefined) {
      const title = path.split("/").pop() ?? path;
      const tab: Tab =
        kind === "markdown"
          ? { id, kind, spaceId: "s", title, path }
          : {
              id,
              kind,
              spaceId: "s",
              title,
              path,
              dirty: false,
              preview: false,
            };
      held.current = [...held.current, tab];
      setTabs(held.current);
    }
    setActive(id);
  };

  // As the card does: each file carries the card's files, in the order the
  // card lists them, the control a turn to it was made with, and the card's
  // own way to open another.
  const show = (
    a: KanbanAttachment,
    turn: readonly KanbanAttachment[] | null = null,
    focus?: string,
  ): void => {
    const path = `${ROOT}/${a.file_name}`;
    const files =
      turn ??
      filesAsListed(
        card.current,
        everyFile({
          attachments: FILES.map((f) => f.a),
          comments: [],
          questions: [],
          outcomes: [],
        }),
      );
    window.__cardFiles.push(`open ${a.file_name}`);
    // The turn made from this file, which leaving it ends.
    let mine: { timer: number | null; over: () => void } | null = null;
    const linked: LinkedFile = {
      mediaType: a.media_type,
      read: readOf(a),
      card: {
        attachment: a,
        files,
        turned: turn !== null,
        focus,
        open: (next, _from, turnedWith) =>
          new Promise<void>((over) => {
            const before = waiting.current;
            if (before !== null) {
              if (before.timer !== null) window.clearTimeout(before.timer);
              before.over();
            }
            const answer = () => {
              waiting.current = null;
              show(next, files, turnedWith);
              over();
            };
            const turn = {
              timer:
                TURN_MS === "held" ? null : window.setTimeout(answer, TURN_MS),
              over,
            };
            mine = turn;
            waiting.current = turn;
            if (TURN_MS === "held") {
              window.__answerTurn = () => {
                if (waiting.current === turn) answer();
              };
            }
          }),
        stop: () => {
          const left = mine;
          if (left === null || waiting.current !== left) return;
          if (left.timer !== null) window.clearTimeout(left.timer);
          waiting.current = null;
          left.over();
        },
        markUp: a.media_type.startsWith("text/")
          ? undefined
          : () => window.__cardFiles.push(`mark up ${a.file_name}`),
      },
    };
    openCardFile(path, linked, {
      open: openTab,
      inPlace: trail.inPlace,
      // As the app's: any tab that shows a file, Markdown's included.
      pathOf: (id) => {
        const tab = held.current.find((t) => t.id === id);
        return tab !== undefined && "path" in tab ? tab.path : undefined;
      },
    });
  };

  return (
    <div className="flex h-full flex-col">
      <div className="relative min-h-0 flex-1">
        <div
          data-testid="phone-card"
          aria-hidden={active !== CARD_TAB}
          className={cn(
            "absolute inset-0 flex flex-col",
            active !== CARD_TAB && "invisible pointer-events-none",
          )}
        >
          <header className="flex h-11 shrink-0 items-center border-b px-4 text-section">
            Check the phone screens
          </header>
          <div
            ref={card}
            data-testid="phone-card-body"
            className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto px-4 py-3"
          >
            {COMMENTS.map((line) => (
              <p key={line} className="text-body">
                {line}
              </p>
            ))}
            <AttachmentContext.Provider
              value={{
                store,
                open: (a) => show(a),
                answers: 0,
                answered: () => {},
              }}
            >
              <AttachmentList attachments={FILES.map((f) => f.a)} />
            </AttachmentContext.Provider>
            {REPLIES.map((line) => (
              <p key={line} className="text-body">
                {line}
              </p>
            ))}
          </div>
        </div>
        <div
          data-testid="phone-file"
          aria-hidden={active === CARD_TAB}
          className={cn(
            "absolute inset-0 px-3 pt-2 pb-2",
            active === CARD_TAB && "invisible pointer-events-none",
          )}
        >
          <EditorStack
            tabs={tabs}
            activeId={active}
            onDirtyChange={() => {}}
            registerHandle={() => {}}
            onCloseTab={() => {}}
            onSetMarkdownView={() => {}}
          />
          <MarkdownStack
            tabs={tabs}
            activeId={active}
            onSetMarkdownView={() => {}}
          />
        </div>
      </div>
      {/* The app's own bar under every screen, as the phone's shell draws it. */}
      <PhoneTabBar
        items={PHONE_BARS[DEFAULT_PHONE_CONTEXT].map((item) => ({
          item,
          state: { current: item.id === "board", expanded: undefined },
        }))}
        onTap={() => {}}
      />
    </div>
  );
}

/**
 * Mounts the phone over the page; `notch` gives it an iPhone's safe areas,
 * `turnMs` the wait of each turn on the desktop.
 */
export function mountCardFiles(
  notch: boolean,
  set: CardSet = "three",
  turnMs: TurnWait = 0,
): void {
  FILES = SETS[set];
  TURN_MS = turnMs;
  window.__cardFiles = [];
  answerDesktopFiles();
  if (notch) {
    document.documentElement.style.setProperty("--safe-top", "47px");
    document.documentElement.style.setProperty("--safe-bottom", "34px");
  }
  const host = document.createElement("div");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    // Over everything the page under it draws, its board's own bar included.
    zIndex: "100",
    background: "var(--background)",
    paddingTop: "var(--safe-top, 0px)",
    paddingBottom: "var(--safe-bottom, 0px)",
  });
  document.body.append(host);
  createRoot(host).render(
    <ThemeProvider>
      <Phone />
    </ThemeProvider>,
  );
}
