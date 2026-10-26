/**
 * A comment or answer draft kept on the board as well as on this device
 * (DL-738), so the person opens it on every device they use.
 *
 * This device's own copy (`fieldDraft.ts`, `keptRecipients.ts`,
 * `keptLinks.ts`) stays the one typed into: it saves on every key, works
 * offline, and outlives a relaunch. The board copy follows it a moment after
 * typing stops, and is retried until the board takes it.
 *
 * Each save names the version this device last read. A save another device
 * overtook is refused with that device's text: this device keeps its own and
 * shows both, and the person picks which stays. Neither is lost.
 */

import { Button } from "@/components/ui/button";
import { warnNotKept } from "@/lib/fieldDraft";
import type {
  DraftTarget,
  HyllaClient,
  KanbanDraft,
  LinkRequest,
} from "@/lib/hylla";
import {
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";

/** How long typing rests before the board copy follows. */
const SAVE_AFTER_MS = 600;
/** How long a save that could not reach the board waits to try again. */
const RETRY_AFTER_MS = 3000;

/** What the box holds. */
interface Content {
  text: string;
  to: readonly string[];
  links: readonly LinkRequest[];
}

/**
 * Where this device is with the board's copy, kept beside the text so a
 * relaunch knows it too: the version last read or saved (`base`), what the
 * box held then (`synced`), and a version sent from this device whose board
 * copy is still to be removed (`sent`).
 */
interface Meta {
  base: string | null;
  synced: string | null;
  sent: string | null;
}

const NO_META: Meta = { base: null, synced: null, sent: null };

/**
 * Where this device keeps a box's place with the board: apart from the
 * typed text's own store, since it is no text the person typed, and any
 * reader of what is typed must never count it as such.
 */
const META_PREFIX = "hylla:board-draft:";

function store(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

function readMeta(key: string): Meta {
  try {
    const raw: unknown = JSON.parse(store()?.getItem(META_PREFIX + key) ?? "");
    if (typeof raw !== "object" || raw === null) return NO_META;
    const m = raw as Record<string, unknown>;
    const str = (v: unknown) => (typeof v === "string" ? v : null);
    return { base: str(m.base), synced: str(m.synced), sent: str(m.sent) };
  } catch {
    return NO_META;
  }
}

function writeMeta(key: string, meta: Meta): void {
  const empty =
    meta.base === null && meta.synced === null && meta.sent === null;
  try {
    const s = store();
    if (empty) {
      s?.removeItem(META_PREFIX + key);
      return;
    }
    if (s === null) throw new Error("this device has no local storage");
    s.setItem(META_PREFIX + key, JSON.stringify(meta));
  } catch (e) {
    warnNotKept(e);
  }
}

function signature(c: Content): string {
  return JSON.stringify([c.text, c.to, c.links]);
}

/** Whether `c` holds anything the board does not have as `meta` says. */
function changed(c: Content, meta: Meta): boolean {
  if (meta.synced === null) return c.text.trim() !== "";
  return signature(c) !== meta.synced;
}

/** What this device's box and the board's copy disagree about. */
export interface DraftClash {
  /** The board's draft now; `null` once another device sent or removed it. */
  current: KanbanDraft | null;
}

/** The board copy's state, and what the person can do about a clash. */
export interface BoardDraft {
  clash: DraftClash | null;
  /** Why the last save did not reach the board, while it is retried. */
  unsaved: string | null;
  /** Saves this device's text over the board's. */
  keepMine: () => void;
  /** Takes the board's text into this device's box. */
  takeTheirs: () => void;
  /** The text was sent: the board's copy goes, as this device last had it. */
  sent: () => Promise<void>;
}

/**
 * Keeps the box's text, recipients and links on the board under `target`,
 * as one draft every device opens. `key` names this box's own copy.
 * `target` `null` keeps the box on this device alone.
 */
export function useBoardDraft({
  client,
  target,
  key,
  text,
  setText,
  to,
  setTo,
  links,
  setLinks,
}: {
  client: HyllaClient;
  target: DraftTarget | null;
  key: string;
  text: string;
  setText: (text: string) => void;
  to: readonly string[];
  setTo: (to: string[]) => void;
  links: readonly LinkRequest[];
  setLinks: (links: LinkRequest[]) => void;
}): BoardDraft {
  const [clash, setClash] = useState<DraftClash | null>(null);
  const [unsaved, setUnsaved] = useState<string | null>(null);
  const content = useRef<Content>({ text, to, links });
  content.current = { text, to, links };
  const setters = useRef({ setText, setTo, setLinks });
  setters.current = { setText, setTo, setLinks };
  const opened = useRef(false);
  const clashing = useRef(false);
  const busy = useRef(false);
  const again = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const targetKey =
    target === null ? null : `${target.card_id}|${target.question_id ?? ""}`;
  const targetRef = useRef(target);
  targetRef.current = target;

  const stopTimer = useCallback((): void => {
    if (timer.current !== undefined) clearTimeout(timer.current);
    timer.current = undefined;
  }, []);

  const showClash = useCallback((next: DraftClash | null): void => {
    clashing.current = next !== null;
    setClash(next);
  }, []);

  const adopt = useCallback(
    (draft: KanbanDraft | null): void => {
      const taken: Content = {
        text: draft?.text ?? "",
        to: draft?.to ?? content.current.to,
        links: draft?.links ?? [],
      };
      content.current = taken;
      setters.current.setText(taken.text);
      if (draft !== null) setters.current.setTo([...draft.to]);
      setters.current.setLinks([...taken.links]);
      writeMeta(key, {
        base: draft?.version ?? null,
        synced: draft === null ? null : signature(taken),
        sent: null,
      });
    },
    [key],
  );

  const save = useCallback(async (): Promise<void> => {
    const on = targetRef.current;
    if (on === null || clashing.current) return;
    if (busy.current) {
      again.current = true;
      return;
    }
    stopTimer();
    const now = content.current;
    const meta = readMeta(key);
    busy.current = true;
    try {
      // A copy still to be removed for text sent from here goes first.
      if (meta.sent !== null) {
        const out = await client.kanbanDraftClear(on, meta.sent);
        writeMeta(key, { ...meta, sent: null });
        if (out.outcome === "stale" && out.current !== undefined) {
          // Another device wrote on since: its text is the draft now.
          if (now.text.trim() === "") adopt(out.current);
          else showClash({ current: out.current });
          setUnsaved(null);
          return;
        }
      }
      if (!changed(now, readMeta(key))) {
        setUnsaved(null);
        return;
      }
      const base = readMeta(key).base;
      if (now.text.trim() === "" && now.links.length === 0) {
        // Nothing left to keep: the board's copy goes too.
        if (base !== null) {
          const out = await client.kanbanDraftClear(on, base);
          if (out.outcome === "stale") {
            showClash({ current: out.current ?? null });
            setUnsaved(null);
            return;
          }
        }
        writeMeta(key, NO_META);
        setUnsaved(null);
        return;
      }
      const out = await client.kanbanDraftSave(
        on,
        { text: now.text, to: [...now.to], links: [...now.links] },
        base,
      );
      if (out.outcome === "saved") {
        writeMeta(key, {
          base: out.draft.version,
          synced: signature(now),
          sent: null,
        });
      } else {
        showClash({ current: out.current ?? null });
      }
      setUnsaved(null);
    } catch (e) {
      // Kept here all the same; tried again until the board takes it.
      setUnsaved(e instanceof Error ? e.message : String(e));
      timer.current = setTimeout(() => void save(), RETRY_AFTER_MS);
    } finally {
      busy.current = false;
      if (again.current) {
        again.current = false;
        timer.current = setTimeout(() => void save(), SAVE_AFTER_MS);
      }
    }
  }, [client, key, adopt, showClash, stopTimer]);

  // Opening the box: the board's copy, or this device's where it is newer.
  // biome-ignore lint/correctness/useExhaustiveDependencies: opened once per target; `targetKey` names it
  useEffect(() => {
    opened.current = false;
    showClash(null);
    setUnsaved(null);
    stopTimer();
    const on = targetRef.current;
    if (on === null) return;
    let live = true;
    const open = async (): Promise<void> => {
      let board: KanbanDraft | null;
      try {
        board = await client.kanbanDraftGet(on);
      } catch (e) {
        if (!live) return;
        // This device's copy is the one shown; the board is asked again.
        setUnsaved(e instanceof Error ? e.message : String(e));
        timer.current = setTimeout(() => void open(), RETRY_AFTER_MS);
        return;
      }
      if (!live) return;
      setUnsaved(null);
      const now = content.current;
      const meta = readMeta(key);
      if (meta.sent !== null) {
        // Sent from here, its copy still to go: the copy is not a draft.
        opened.current = true;
        if (board !== null && board.version !== meta.sent) {
          writeMeta(key, { ...meta, sent: null });
          adopt(board);
          return;
        }
        void save();
        return;
      }
      const dirty = changed(now, meta);
      if (board === null) {
        // Sent or thrown away on another device: not to be brought back.
        if (meta.base !== null && !dirty) adopt(null);
        opened.current = true;
        if (dirty) void save();
        return;
      }
      if (!dirty || now.text.trim() === "") adopt(board);
      else if (meta.base === board.version) {
        opened.current = true;
        void save();
        return;
      } else showClash({ current: board });
      opened.current = true;
    };
    void open();
    return () => {
      live = false;
      stopTimer();
    };
  }, [targetKey, client, key]);

  // Typing: the board's copy follows once typing rests.
  // biome-ignore lint/correctness/useExhaustiveDependencies: what is typed is read through `content`
  useEffect(() => {
    if (!opened.current || clashing.current || target === null) return;
    if (!changed(content.current, readMeta(key))) return;
    stopTimer();
    timer.current = setTimeout(() => void save(), SAVE_AFTER_MS);
  }, [text, to, links]);

  const keepMine = useCallback((): void => {
    const current = clash?.current ?? null;
    const meta = readMeta(key);
    writeMeta(key, {
      base: current?.version ?? null,
      synced: meta.synced,
      sent: null,
    });
    showClash(null);
    void save();
  }, [clash, key, save, showClash]);

  const takeTheirs = useCallback((): void => {
    adopt(clash?.current ?? null);
    showClash(null);
  }, [clash, adopt, showClash]);

  const sent = useCallback(async (): Promise<void> => {
    stopTimer();
    showClash(null);
    const base = readMeta(key).base;
    if (base === null) {
      writeMeta(key, NO_META);
      return;
    }
    // Kept until the board says it is gone, so a dropped link cannot bring
    // the sent text back as a draft.
    writeMeta(key, { base: null, synced: null, sent: base });
    const on = targetRef.current;
    if (on === null) return;
    try {
      await client.kanbanDraftClear(on, base);
      writeMeta(key, NO_META);
      setUnsaved(null);
    } catch (e) {
      setUnsaved(e instanceof Error ? e.message : String(e));
      timer.current = setTimeout(() => void save(), RETRY_AFTER_MS);
    }
  }, [client, key, save, showClash, stopTimer]);

  return { clash, unsaved, keepMine, takeTheirs, sent };
}

/**
 * Says where the board's copy stands when it needs the person: another
 * device wrote on since, with its text beside this one's, or the board
 * could not be reached yet.
 */
export function DraftConflict({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  return draft.clash !== null ? (
    <DraftClashNotice draft={draft} />
  ) : (
    <DraftUnsavedNotice draft={draft} />
  );
}

/**
 * Another device wrote on the draft since this one read it: its text beside
 * this one's, and the two ways on. `null` while they agree.
 */
export function DraftClashNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  const { clash } = draft;
  if (clash !== null) {
    return (
      // Shown whole over the box (`data-composer-whole`): the person chooses
      // between two texts, so each is read whole, never through a small
      // scrolling box; the thread above gives way instead.
      <div
        role="alert"
        data-testid="draft-clash"
        data-composer-whole=""
        className="flex flex-col gap-2 rounded-md border border-border p-3 text-body"
      >
        <p>
          {clash.current === null
            ? "This draft was sent or removed on the other device. Your text is kept here."
            : "This draft changed on the other device. Your text is kept here."}
        </p>
        {clash.current !== null && (
          <>
            <p className="text-small text-muted-foreground">
              The other device's text:
            </p>
            <blockquote className="whitespace-pre-wrap break-words border-l-2 border-border pl-3">
              {clash.current.text}
            </blockquote>
          </>
        )}
        <div className="flex flex-wrap gap-2">
          <Button type="button" variant="outline" onClick={draft.keepMine}>
            Keep my text
          </Button>
          <Button type="button" variant="outline" onClick={draft.takeTheirs}>
            {clash.current === null
              ? "Clear it here too"
              : "Use the other device's text"}
          </Button>
        </div>
      </div>
    );
  }
  return null;
}

/**
 * The board could not be reached for the last save: the text is kept here
 * and saved once it can be. `null` while the board has it.
 */
export function DraftUnsavedNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  const { unsaved } = draft;
  if (unsaved !== null) {
    return (
      <p
        role="status"
        data-testid="draft-unsaved"
        className="text-small text-muted-foreground"
      >
        Saved on this device. It reaches your other devices once the board can
        be reached ({unsaved}).
      </p>
    );
  }
  return null;
}
