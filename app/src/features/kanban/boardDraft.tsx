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
import { onBoardRead } from "@/lib/boardReader";
import {
  type FieldSet,
  fieldPaused,
  placeOf,
  readPart,
  useBoxChanges,
  warnNotKept,
  writeParts,
} from "@/lib/fieldDraft";
import {
  type DraftTarget,
  draftRefusalKind,
  draftRefused,
  type HyllaClient,
  type KanbanDraft,
  type LinkRequest,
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
 * box held then (`synced`), a version sent from this device whose board
 * copy is still to be removed (`sent`), what a save whose answer has not
 * come back carried (`pending`), and whether text was sent from here whose
 * board copy is still to go (`posted`).
 *
 * `pending` is what tells this device's own copy from another device's when
 * a save's answer is lost: a board copy that carries it is this box's text,
 * and once that text is sent it is no draft.
 */
interface Meta {
  base: string | null;
  synced: string | null;
  sent: string | null;
  pending?: string | null;
  posted?: boolean;
}

const NO_META: Meta = { base: null, synced: null, sent: null };

/** A box whose words the board does not hold as the box does. */
export interface UnsavedDraft {
  /** The draft on the board: its card, and its question for an answer. */
  id: string;
  /** Which box, in the words the person knows it by. */
  what: string;
  /** Why the board does not hold its words. */
  why: string;
}

/** What a quit asks of each open box. */
interface OwedBox {
  /** Saves now what the box owes the board, and waits for saves on their way. */
  flush: () => Promise<void>;
  /** Why the board does not hold the box's words now; `null` when it does. */
  unsaved: () => UnsavedDraft | null;
}

/**
 * Every open box, for a quit. A quit ends the page at once, so a save still
 * waiting for typing to rest would never run: the board would keep older
 * words than this device, and every other device would open those.
 */
const owed = new Set<OwedBox>();

/**
 * Every open box whose words the board does not hold as the box does, now.
 * Read at any moment, a save still on its way included, so a quit that stops
 * waiting can still say what it leaves behind.
 */
export function unsavedBoardDrafts(): UnsavedDraft[] {
  return [...owed].flatMap((box) => {
    const left = box.unsaved();
    return left === null ? [] : [left];
  });
}

/**
 * Saves now what every open box owes the board, and waits for saves already
 * on their way; then says which boxes the board still does not hold. A save
 * the board refuses or cannot take is kept on this device as always, so this
 * never throws; the caller bounds how long it waits.
 */
export async function flushBoardDrafts(): Promise<UnsavedDraft[]> {
  await Promise.all([...owed].map((box) => box.flush()));
  return unsavedBoardDrafts();
}

/**
 * Where this device keeps a box's place with the board: the `place` part of
 * the box's own record (`fieldDraft.placeOf`), apart from the typed text, so
 * no reader of what is typed counts it as text; in the same record, so the
 * place is never on disk at another generation than the words.
 */
function readMeta(key: string): Meta {
  try {
    const raw: unknown = JSON.parse(readPart(placeOf(key)) || "null");
    if (typeof raw !== "object" || raw === null) return NO_META;
    const m = raw as Record<string, unknown>;
    const str = (v: unknown) => (typeof v === "string" ? v : null);
    return {
      base: str(m.base),
      synced: str(m.synced),
      sent: str(m.sent),
      pending: str(m.pending),
      posted: m.posted === true,
    };
  } catch {
    return NO_META;
  }
}

function writeMeta(key: string, meta: Meta): void {
  const pending = meta.pending ?? null;
  const posted = meta.posted === true;
  const empty =
    meta.base === null &&
    meta.synced === null &&
    meta.sent === null &&
    pending === null &&
    !posted;
  const { box, part } = placeOf(key);
  try {
    // Kept as small as it can be: what is not set is left out.
    writeParts(box, [
      [
        part,
        empty
          ? ""
          : JSON.stringify({
              base: meta.base,
              synced: meta.synced,
              sent: meta.sent,
              ...(pending === null ? {} : { pending }),
              ...(posted ? { posted } : {}),
            }),
      ],
    ]);
  } catch (e) {
    warnNotKept(e);
  }
}

/** A failure's own words, as the person reads them. */
function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A refusal as this device keeps it: `n` tells each one from the last. */
type HeldRefusal = Omit<DraftRefusal, "held"> & { n: number };

/** Counts refusals, so one in the same words as the last is a new one. */
let refusalsSaid = 0;

/** The board's refusal `e` of the call at `at`, as the notice says it. */
function refusalOf(at: DraftRefusedAt, e: unknown): HeldRefusal {
  refusalsSaid += 1;
  return { at, reason: said(e), kind: draftRefusalKind(e), n: refusalsSaid };
}

function signature(c: Content): string {
  return JSON.stringify([c.text, c.to, c.links]);
}

/** The signature of what a board copy holds, as `signature` writes it. */
function signatureOf(draft: KanbanDraft): string {
  return signature({
    text: draft.text,
    to: draft.to,
    links: draft.links ?? [],
  });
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

/**
 * Which call the board read and refused. Each leaves this device's box and
 * the board's copy in a different state, so each is said in its own words.
 */
export type DraftRefusedAt =
  /** A save: the board keeps none of the newest words. */
  | "save"
  /** A read: the box shows this device's copy, not the board's. */
  | "read"
  /** Removing the draft from an emptied box: the board's copy stays. */
  | "clear"
  /**
   * Removing the copy of words already sent, or the read that looks for that
   * copy first: the copy, if the board has one, stays.
   */
  | "sent";

/** Why the board refused the draft, and at which call. */
export interface DraftRefusal {
  at: DraftRefusedAt;
  /** The board's own words, shown only on request. */
  reason: string;
  /**
   * The refusal the board named (`refusal_kind`), said in plain words;
   * `null` when it named none.
   */
  kind: string | null;
  /**
   * Whether this device's box holds words now. A refused read shows the box,
   * so its notice must not speak of words an empty box does not have.
   */
  held: boolean;
}

/** The board copy's state, and what the person can do about a clash. */
export interface BoardDraft {
  clash: DraftClash | null;
  /** Why the last save did not reach the board, while it is retried. */
  unsaved: string | null;
  /**
   * The card was deleted, so the board keeps no draft for it and none is
   * tried again; the text stays in this device's box.
   */
  gone: boolean;
  /**
   * Why the board refused the text while the card is archived, in the words
   * the person reads; the text stays in this device's box, and is saved
   * once the card is unarchived.
   */
  archived: string | null;
  /**
   * Why the board read the last call and refused it, in its own words. No
   * retry can change that, so none runs; the text stays in this device's
   * box, and the next change to it is offered to the board again.
   */
  refused: DraftRefusal | null;
  /**
   * Changes each time the board refuses a call, the same refusal again
   * included, so the box brings each one into view; 0 while none shows.
   */
  refusals: number;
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
 * `target` `null` keeps the box on this device alone. `label` names the box
 * where a quit says its words did not reach the board.
 */
export function useBoardDraft({
  client,
  target,
  key,
  label = "A draft",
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
  /** The box, as a quit names it: "Your comment on “Plan”". */
  label?: string;
  text: string;
  /** Sets the box's text; the board's copy is set as not typed. */
  setText: (text: string, how?: FieldSet) => void;
  to: readonly string[];
  setTo: (to: string[]) => void;
  links: readonly LinkRequest[];
  setLinks: (links: LinkRequest[]) => void;
}): BoardDraft {
  const [clash, setClash] = useState<DraftClash | null>(null);
  const [unsaved, showUnsaved] = useState<string | null>(null);
  // Read by a quit, which may ask before the page renders again.
  const unsavedRef = useRef<string | null>(null);
  const setUnsaved = useCallback((why: string | null): void => {
    unsavedRef.current = why;
    showUnsaved(why);
  }, []);
  const labelRef = useRef(label);
  labelRef.current = label;
  const [gone, setGone] = useState(false);
  const [archived, setArchived] = useState<string | null>(null);
  const [refused, setRefused] = useState<HeldRefusal | null>(null);
  // Read by the saves themselves, which outlive the render that began them.
  const goneRef = useRef(false);
  const archivedRef = useRef(false);
  const content = useRef<Content>({ text, to, links });
  content.current = { text, to, links };
  const setters = useRef({ setText, setTo, setLinks });
  setters.current = { setText, setTo, setLinks };
  const opened = useRef(false);
  const clashing = useRef(false);
  const busy = useRef(false);
  const again = useRef(false);
  // Whichever of a save or a send holds the line to the board, for the other
  // to wait on.
  const flight = useRef<Promise<void> | null>(null);
  // Counts the sends, so a save that began before one never writes the sent
  // text back as a draft.
  const sends = useRef(0);
  // The next save is asked what the board holds, even with nothing new.
  const probe = useRef(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const targetKey =
    target === null ? null : `${target.card_id}|${target.question_id ?? ""}`;
  const targetRef = useRef(target);
  targetRef.current = target;
  // This opening of the box: a new one for each target, `null` once the box
  // closes. A save or send begun under another opening speaks to the board
  // no more, so a closed box never writes over what a later box keeps.
  const life = useRef<object | null>(null);
  const awake = useCallback((): (() => boolean) => {
    const mine = life.current;
    return () => mine !== null && life.current === mine;
  }, []);
  // The newest save, for a save of an earlier target to hand its owed
  // follow-up on to.
  const latestSave = useRef<() => Promise<void>>(async () => {});
  // Set when the box was opened, or a save asked for, while this device's
  // copy could not be read: its words and place with the board read as none
  // then, so the choice between the two copies was made without them. Once
  // the copy can be read the box is opened again, and chooses with it.
  const blind = useRef(false);
  // Whether the board held a copy at the last open; unknown counts as held,
  // so a save never goes out unversioned over a copy not yet read.
  const boardHeld = useRef(true);
  const [sighted, setSighted] = useState(0);
  useBoxChanges(key, () => {
    if (!blind.current || fieldPaused(key)) return;
    blind.current = false;
    setSighted((n) => n + 1);
  });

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
      setters.current.setText(taken.text, { typed: false });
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

  /**
   * Takes the box's one line to the board: a save or a send that finds it
   * taken waits, so neither reads a version the other is about to replace.
   * The returned function gives it back.
   */
  const take = useCallback((): (() => void) => {
    busy.current = true;
    let done = (): void => {};
    flight.current = new Promise<void>((r) => {
      done = r;
    });
    return () => {
      busy.current = false;
      flight.current = null;
      done();
    };
  }, []);

  /**
   * Arms the save asked for while the line to the board was taken. It goes
   * to the box open now, which may name another target than the one whose
   * save or send held the line; a closed box saves nothing.
   */
  const follow = useCallback((): void => {
    if (!again.current) return;
    again.current = false;
    if (life.current === null) return;
    stopTimer();
    timer.current = setTimeout(() => void latestSave.current(), SAVE_AFTER_MS);
  }, [stopTimer]);

  /**
   * Takes away the board's copy of text sent from here. `false` when another
   * device's newer text is there instead: it stays, taken into an empty box
   * or shown beside what the box holds by then.
   */
  const removeSent = useCallback(
    async (on: DraftTarget, alive: () => boolean): Promise<boolean> => {
      const meta = readMeta(key);
      if (meta.sent === null && meta.posted !== true) return true;
      const pending = meta.pending ?? null;
      const ours = (d: KanbanDraft) =>
        pending !== null && signatureOf(d) === pending;
      let version = meta.sent;
      if (version === null && pending !== null) {
        // A first draft whose save's answer was lost: the board's copy is
        // the sent text only when it carries what that save did.
        const board = await client.kanbanDraftGet(on);
        if (!alive()) return false;
        if (board !== null && ours(board)) version = board.version;
      }
      let hopped = false;
      while (version !== null) {
        const out = await client.kanbanDraftClear(on, version);
        if (!alive()) return false;
        if (out.outcome !== "stale" || out.current === undefined) break;
        // This device's own save landed over the version it knew, its
        // answer lost: that copy is the sent text too.
        if (!hopped && ours(out.current) && out.current.version !== version) {
          hopped = true;
          version = out.current.version;
          continue;
        }
        // Another device wrote on since: its text is the draft now.
        writeMeta(key, NO_META);
        // Read now, not when the removal began: a send empties the box only
        // on the render after it.
        if (content.current.text.trim() === "") adopt(out.current);
        else showClash({ current: out.current });
        return false;
      }
      writeMeta(key, {
        ...readMeta(key),
        sent: null,
        pending: null,
        posted: false,
      });
      return true;
    },
    [client, key, adopt, showClash],
  );

  /**
   * Saves the box over the version this device read. Asked to (`probe`), it
   * saves even a box holding just what it last saved: how the board refuses
   * it tells a draft sent or cleared elsewhere from a card deleted or
   * archived.
   */
  const save = useCallback(async (): Promise<void> => {
    const alive = awake();
    if (!alive()) return;
    const on = targetRef.current;
    if (on === null || clashing.current || goneRef.current) return;
    if (busy.current) {
      again.current = true;
      return;
    }
    // Over a board copy, a save now would name no version and could carry
    // words older than the ones this device keeps, so the box waits and opens
    // again once it can read. With no board copy, the save is the only place
    // the words are kept, and another device's copy makes the board refuse it.
    if (fieldPaused(key) && boardHeld.current) {
      blind.current = true;
      return;
    }
    const ask = probe.current;
    probe.current = false;
    stopTimer();
    const now = content.current;
    const round = sends.current;
    const give = take();
    // What `pending` held before this save marked its own words there; set
    // once it does, so a refusal can put it back.
    let pendingBefore: string | null | undefined;
    // The call on its way, so a refusal says what the board refused.
    let at: DraftRefusedAt = "sent";
    // The board refused to remove the sent copy: it stays, and the new words
    // are saved over it all the same, so a removal the board keeps refusing
    // never holds them back.
    let sentStays = false;
    try {
      // A copy still to be removed for text sent from here goes first, tried
      // once per save.
      let removed: boolean;
      try {
        removed = await removeSent(on, alive);
      } catch (e) {
        if (!draftRefused(e)) throw e;
        if (!alive()) return;
        setRefused(refusalOf("sent", e));
        sentStays = true;
        removed = true;
      }
      if (!alive()) return;
      if (!removed) {
        setUnsaved(null);
        return;
      }
      // Sent meanwhile: `now` is the sent text, and no draft.
      if (sends.current !== round) return;
      const meta = readMeta(key);
      const dirty = changed(now, meta);
      if (!dirty && !ask) {
        setUnsaved(null);
        return;
      }
      // Over the sent copy while it stays, so the new words replace it.
      const base = sentStays ? (meta.base ?? meta.sent) : meta.base;
      if (now.text.trim() === "" && now.links.length === 0) {
        // Nothing to save, and the sent copy the refusal names is still
        // there: its notice stays.
        if (sentStays) {
          setUnsaved(null);
          return;
        }
        // Nothing left to keep: the board's copy goes too.
        if (base !== null) {
          at = "clear";
          const out = await client.kanbanDraftClear(on, base);
          if (!alive()) return;
          // Text typed and sent meanwhile: the send's own place stays.
          if (sends.current !== round) return;
          if (out.outcome === "stale") {
            showClash({ current: out.current ?? null });
            setUnsaved(null);
            return;
          }
        }
        writeMeta(key, NO_META);
        // No words are left here for an archived card, or the board, to
        // refuse.
        archivedRef.current = false;
        setArchived(null);
        setRefused(null);
        setUnsaved(null);
        return;
      }
      const mine = signature(now);
      // What an earlier save carried whose answer never came: a refusal
      // that names it is this device's own words, not another device's.
      const lost = meta.pending ?? null;
      pendingBefore = lost;
      writeMeta(key, { ...meta, pending: mine });
      at = "save";
      const out = await client.kanbanDraftSave(
        on,
        { text: now.text, to: [...now.to], links: [...now.links] },
        base,
      );
      // Closed meanwhile: `pending` stays, so the box opened next knows
      // these words as this device's own if the board took them.
      if (!alive()) return;
      // Answered, so these words were not refused. A sent copy whose removal
      // was refused stays on an archived card, where nothing was written.
      if (!sentStays || out.outcome !== "archived") setRefused(null);
      const after = readMeta(key);
      if (out.outcome === "gone") {
        // Nothing of it is on the board, so nothing is left to remove.
        writeMeta(key, NO_META);
        goneRef.current = true;
        setGone(true);
        setUnsaved(null);
        return;
      }
      if (out.outcome === "archived") {
        // Nothing was written: the save before this one stays the one
        // whose answer may be lost.
        writeMeta(key, { ...after, pending: lost });
        // The board checks the card before the version, so this refusal
        // never says whether the draft was sent, cleared or written on
        // elsewhere meanwhile; the draft itself does.
        at = "read";
        const board = await client.kanbanDraftGet(on);
        if (!alive() || sends.current !== round) return;
        const held = readMeta(key);
        if (
          (board?.version ?? null) !== held.base &&
          !changed(content.current, held)
        ) {
          // Nothing typed here since it was last saved: the other device's
          // send, clear or newer save is the draft now, and no words of this
          // box's are refused.
          adopt(board);
          archivedRef.current = false;
          setArchived(null);
          setUnsaved(null);
          return;
        }
        archivedRef.current = true;
        setArchived(out.message);
        // Typed here over a draft another device sent, cleared or wrote on
        // since: said as on a card not archived, so the words it held are
        // never sent a second time unknowingly. This device's own save,
        // landed with its answer lost, is no other device's.
        if (
          (board?.version ?? null) !== held.base &&
          (board === null || signatureOf(board) !== lost)
        )
          showClash({ current: board });
        return;
      }
      archivedRef.current = false;
      setArchived(null);
      if (sends.current !== round) {
        // Sent while this save was on its way: the copy it wrote is the
        // sent text, for the send to take away.
        writeMeta(key, {
          ...after,
          sent: out.outcome === "saved" ? out.draft.version : after.sent,
          pending: null,
          posted: out.outcome === "saved" ? false : after.posted,
        });
        setUnsaved(null);
        return;
      }
      if (out.outcome === "saved") {
        writeMeta(key, {
          base: out.draft.version,
          synced: mine,
          sent: null,
        });
      } else if (
        out.current !== undefined &&
        lost !== null &&
        signatureOf(out.current) === lost
      ) {
        // Its own earlier save landed unanswered: the next save goes on
        // over it.
        writeMeta(key, {
          base: out.current.version,
          synced: lost,
          sent: null,
        });
        again.current = true;
      } else if (!changed(content.current, after)) {
        // Nothing typed here since it was last saved: the other device's
        // send, clear or newer save is the draft now.
        adopt(out.current ?? null);
      } else {
        writeMeta(key, { ...after, pending: null });
        showClash({ current: out.current ?? null });
      }
      setUnsaved(null);
    } catch (e) {
      // A closed box tries nothing again: the box opened next owns the key.
      if (!alive()) return;
      if (draftRefused(e)) {
        // The board read these words and refused them: trying the same
        // again can never land, so nothing is retried. They stay here, the
        // refusal is said, and the next change is offered again.
        // Nothing was written, so the save before this one stays the one
        // whose answer may be lost.
        if (pendingBefore !== undefined) {
          writeMeta(key, { ...readMeta(key), pending: pendingBefore });
        }
        setUnsaved(null);
        setRefused(refusalOf(at, e));
        return;
      }
      // Kept here all the same; tried again until the board takes it. A
      // question to the board stays one when tried again, its answer owed.
      if (ask) probe.current = true;
      setUnsaved(said(e));
      timer.current = setTimeout(() => void save(), RETRY_AFTER_MS);
    } finally {
      give();
      follow();
    }
  }, [
    client,
    key,
    adopt,
    awake,
    follow,
    removeSent,
    setUnsaved,
    showClash,
    stopTimer,
    take,
  ]);
  latestSave.current = save;

  // A quit's flush: the save typing armed runs now, and any save on its way
  // is waited for. A save that finds the line taken arms its follow-up for
  // when the line is given back, so that follow-up is run now as well.
  // biome-ignore lint/correctness/useExhaustiveDependencies: registered once per target; `targetKey` names it
  useEffect(() => {
    const flush = async (): Promise<void> => {
      for (let round = 0; round < 3; round++) {
        if (!opened.current) return;
        if (timer.current !== undefined) {
          stopTimer();
          await latestSave.current();
        }
        if (flight.current === null && timer.current === undefined) return;
        while (flight.current !== null) await flight.current;
      }
    };
    // Whether the board holds what the box holds, read from what this device
    // knows: a save the board answered "saved" holds; one it has not
    // answered, or could not take, does not.
    const unsaved = (): UnsavedDraft | null => {
      const on = targetRef.current;
      if (on === null) return null;
      const now = content.current;
      // Nothing typed here is left to lose.
      if (now.text.trim() === "" && now.links.length === 0) return null;
      const left = (why: string): UnsavedDraft => ({
        id: `${on.card_id}|${on.question_id ?? ""}`,
        what: labelRef.current,
        why,
      });
      if (goneRef.current) {
        return left("Its card was deleted, so the board keeps no draft of it.");
      }
      if (archivedRef.current) {
        return left("Its card is archived, so the board takes no draft of it.");
      }
      if (clashing.current) {
        return left(
          "It changed on another device. The board keeps the other device's text; yours was not written over it.",
        );
      }
      const meta = readMeta(key);
      // Sent from here: the words are a comment now, not a draft.
      if (meta.sent !== null || meta.posted === true) return null;
      const reach = unsavedRef.current;
      if (busy.current) return left("The board had not answered its save.");
      // Said as what happened, not why: an unreachable board and one that
      // cannot write fail the same way here.
      if (!opened.current) {
        return left(
          reach === null
            ? "The board had not been read for it yet."
            : `The board did not take it: ${reach}`,
        );
      }
      if (!changed(now, meta)) return null;
      return left(
        reach === null
          ? "It was not saved yet."
          : `The board did not take it: ${reach}`,
      );
    };
    const box: OwedBox = { flush, unsaved };
    owed.add(box);
    return () => {
      owed.delete(box);
    };
  }, [targetKey]);

  // Opening the box: the board's copy, or this device's where it is newer.
  // Opened again once a choice made without this device's copy can see it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: opened once per target and per `sighted`; `targetKey` names the target
  useEffect(() => {
    opened.current = false;
    blind.current = false;
    boardHeld.current = true;
    showClash(null);
    setUnsaved(null);
    setRefused(null);
    goneRef.current = false;
    setGone(false);
    archivedRef.current = false;
    setArchived(null);
    stopTimer();
    life.current = {};
    const close = (): void => {
      life.current = null;
      stopTimer();
    };
    const on = targetRef.current;
    if (on === null) return close;
    let live = true;
    const open = async (): Promise<void> => {
      let board: KanbanDraft | null;
      try {
        board = await client.kanbanDraftGet(on);
      } catch (e) {
        if (!live) return;
        // This device's copy is the one shown. A board that refused the
        // read is said, never asked again; one not reached is.
        if (draftRefused(e)) {
          setRefused(refusalOf("read", e));
          // Rare edge: returning before `opened.current = true` means this
          // box offers the board no later save until it opens again, though
          // the notice says only that the read was refused. Card
          // draft-open-refusal-stops-later-saves-2026-11-06.
          return;
        }
        setUnsaved(said(e));
        timer.current = setTimeout(() => void open(), RETRY_AFTER_MS);
        return;
      }
      if (!live) return;
      setUnsaved(null);
      boardHeld.current = board !== null;
      // The board's copy is shown meanwhile, never saved over this device's.
      if (fieldPaused(key)) blind.current = true;
      const now = content.current;
      const meta = readMeta(key);
      if (meta.sent !== null || meta.posted === true) {
        // Sent from here, its copy still to go: the copy is not a draft.
        opened.current = true;
        void save();
        return;
      }
      // This device's own save, landed with its answer lost, as when a quit
      // stopped waiting for it: the board's copy is this box's words, never
      // another device's.
      const lost = meta.pending ?? null;
      if (board !== null && lost !== null && signatureOf(board) === lost) {
        const own: Meta = { base: board.version, synced: lost, sent: null };
        writeMeta(key, own);
        opened.current = true;
        if (changed(now, own)) void save();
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
      // Changed here over the version the board still has, emptied included:
      // this device's box is the newer one.
      if (dirty && meta.base === board.version) {
        opened.current = true;
        void save();
        return;
      }
      if (!dirty || now.text.trim() === "") adopt(board);
      else showClash({ current: board });
      opened.current = true;
    };
    void open();
    return () => {
      live = false;
      close();
    };
  }, [targetKey, client, key, sighted]);

  // Typing: the board's copy follows once typing rests.
  // biome-ignore lint/correctness/useExhaustiveDependencies: what is typed is read through `content`
  useEffect(() => {
    if (!opened.current || clashing.current || target === null) return;
    // An archived card takes nothing until it is unarchived; a board read
    // tries again (below), never each key.
    if (archivedRef.current) return;
    if (!changed(content.current, readMeta(key))) return;
    stopTimer();
    timer.current = setTimeout(() => void save(), SAVE_AFTER_MS);
  }, [text, to, links]);

  // Another device sent, cleared or wrote on the draft while this box is
  // open: read only when the box opened, this device would still hold the
  // sent words, ready to send twice. Each board read that moved asks again.
  // A box the person typed into since shows the clash, never wiped; a card
  // deleted meanwhile keeps the words and says so.
  // biome-ignore lint/correctness/useExhaustiveDependencies: listens once per target; `targetKey` names it
  useEffect(() => {
    let live = true;
    let retry: ReturnType<typeof setTimeout> | undefined;
    const ask = async (): Promise<void> => {
      clearTimeout(retry);
      retry = undefined;
      const on = targetRef.current;
      if (on === null || !opened.current) return;
      // Unarchived elsewhere moves the board too: the board is asked, even
      // with nothing new here, so the kept words go and the notice ends.
      if (archivedRef.current) {
        probe.current = true;
        void save();
        return;
      }
      const before = JSON.stringify(readMeta(key));
      let board: KanbanDraft | null;
      try {
        board = await client.kanbanDraftGet(on);
      } catch (e) {
        if (!live) return;
        // A refused read answers the same however often it is asked.
        if (draftRefused(e)) {
          setRefused(refusalOf("read", e));
          return;
        }
        // The mark moves only on a write, so no later board read may come:
        // this read is tried again until it answers, one at a time, and no
        // longer once the box closes.
        retry = setTimeout(() => void ask(), RETRY_AFTER_MS);
        return;
      }
      // Saved, sent or read again here meanwhile: this answer predates it.
      const meta = readMeta(key);
      if (!live || JSON.stringify(meta) !== before) return;
      // Sent from here, its board copy still to go: that copy is no draft.
      if (meta.sent !== null || meta.posted === true) return;
      if ((board?.version ?? null) === meta.base) return;
      // An empty box takes what another device wrote: no words here to keep.
      if (content.current.text.trim() === "") {
        if (!clashing.current) adopt(board);
        return;
      }
      // Gone from the board, or changed under words here: the save's own
      // answer says which, takes the other device's words into a box that
      // holds only what it last saved, and never loses words typed since.
      probe.current = true;
      void save();
    };
    const stop = onBoardRead(() => void ask());
    return () => {
      live = false;
      clearTimeout(retry);
      stop();
    };
  }, [targetKey, client, key, save]);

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
    sends.current += 1;
    const meta = readMeta(key);
    const version = meta.base ?? meta.sent;
    // Kept until the board says it is gone, so a dropped link, a relaunch or
    // a save still on its way cannot bring the sent text back as a draft.
    writeMeta(key, {
      base: null,
      synced: null,
      sent: version,
      pending: meta.pending ?? null,
      posted: version === null && (meta.pending ?? null) !== null,
    });
    const on = targetRef.current;
    if (on === null) return;
    const alive = awake();
    // A save on its way names the version the board holds once it lands.
    while (flight.current !== null) await flight.current;
    // Closed meanwhile: the copy stays marked sent, for the box opened next
    // to take away.
    if (!alive()) return;
    const give = take();
    try {
      await removeSent(on, alive);
      if (!alive()) return;
      setUnsaved(null);
      // The words a refusal named were sent, so it speaks of nothing now.
      setRefused(null);
    } catch (e) {
      if (!alive()) return;
      // A removal the board refused answers the same however often it is
      // tried, so it is said and not tried again.
      if (draftRefused(e)) {
        setUnsaved(null);
        setRefused(refusalOf("sent", e));
        return;
      }
      setUnsaved(said(e));
      timer.current = setTimeout(() => void save(), RETRY_AFTER_MS);
    } finally {
      give();
      follow();
    }
  }, [
    key,
    awake,
    follow,
    removeSent,
    save,
    setUnsaved,
    showClash,
    stopTimer,
    take,
  ]);

  return {
    clash,
    unsaved,
    gone,
    archived,
    // Read at each render, not when refused: the box may fill or empty after.
    refused:
      refused === null
        ? null
        : {
            at: refused.at,
            reason: refused.reason,
            kind: refused.kind,
            held: text.trim() !== "",
          },
    refusals: refused?.n ?? 0,
    keepMine,
    takeTheirs,
    sent,
  };
}

/**
 * Says where the board's copy stands when it needs the person, each notice
 * as a card's box says it: another device wrote on since, with its text
 * beside this one's; the board keeps none of the words, as the card is
 * deleted or archived; the board read a call and refused it; or the board
 * could not be reached yet.
 */
export function DraftConflict({ draft }: { draft: BoardDraft }): ReactElement {
  return (
    <>
      <DraftClashNotice draft={draft} />
      <DraftNotKeptNotice draft={draft} />
      <DraftUnreachedNotice draft={draft} />
    </>
  );
}

/** A clash choice: as wide as the notice at most, its words wrapping. */
const CLASH_CHOICE =
  "h-auto min-h-(--touch-target) max-w-full whitespace-normal py-1 text-left [overflow-wrap:anywhere]";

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
          <Button
            type="button"
            variant="outline"
            className={CLASH_CHOICE}
            onClick={draft.keepMine}
          >
            Keep my text
          </Button>
          <Button
            type="button"
            variant="outline"
            className={CLASH_CHOICE}
            onClick={draft.takeTheirs}
          >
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
 * The board keeps none of the box's words: the card is deleted or archived,
 * or the board refused them.
 */
export function notKept(draft: BoardDraft): boolean {
  return draft.gone || draft.archived !== null || draft.refused !== null;
}

/**
 * Why the board refused, in plain words, by the kind it named
 * (`hylla_fe_api::drafts::DraftRefusalKind`). Each says what the board does,
 * so "so it did not …" follows it. The board's own words name ids a person
 * cannot act on, so they wait behind "Show the detail".
 */
const REFUSAL_WHY: ReadonlyMap<string, string> = new Map([
  ["run_card", "The board keeps no draft for a run's step"],
  ["not_on_board", "The board does not have this card or question now"],
  [
    "not_a_card",
    "The board keeps drafts only for cards, and this is not a card",
  ],
  ["bad_id", "The board could not read which card or question this is for"],
  ["bad_version", "The board could not read which copy of this draft you have"],
  ["bad_draft", "The board could not tell what this draft is for"],
  ["too_long", "The board takes no draft this long"],
  [
    "bad_recipient",
    "The board could not tell who one of the names you picked is",
  ],
  ["bad_link", "The board could not read one of the links in your words"],
  ["archived", "The board changes no draft on an archived card"],
]);

/** What the board did not do, by the call it refused. */
const REFUSED_CALL: Record<DraftRefusedAt, string> = {
  save: "save this draft",
  read: "open its copy of this draft",
  clear: "remove this draft",
  sent: "remove the draft of the words you sent",
};

/** The lead when the board named no kind, or one this app does not know. */
const REFUSED_PLAIN: Record<DraftRefusedAt, string> = {
  save: "The board refused to save this draft.",
  read: "The board refused to open its copy of this draft.",
  clear: "The board refused to remove this draft.",
  sent: "Your words were sent, but the board refused to remove their draft.",
};

/**
 * Where a refusal leaves the words, by the call the board refused. `held`
 * says whether this device's box holds words now.
 */
const REFUSED_LEFT: Record<DraftRefusedAt, (held: boolean) => string> = {
  save: () =>
    "Your words are still here, on this device only. Your other devices do not have them.",
  read: (held) =>
    held
      ? "You see the words saved on this device. Another device may have newer words."
      : "This device has no saved words for it. Another device may have some.",
  clear: () => "Your other devices may still show its old words.",
  // Said the same when the board refused the read that looks for the copy:
  // either way the words were sent and their draft may stay.
  sent: () =>
    "Your other devices may still show it as a draft. Do not send it again.",
};

/** One sentence: why, in plain words, and which call the board refused. */
function refusedLead(at: DraftRefusedAt, kind: string | null): string {
  const why = kind === null ? undefined : REFUSAL_WHY.get(kind);
  return why === undefined
    ? REFUSED_PLAIN[at]
    : `${why}, so it did not ${REFUSED_CALL[at]}.`;
}

/**
 * The board keeps none of the words: the card was deleted, or is archived,
 * or the board refused them. A refusal is said loudly, as an error: the
 * person was not told by anything else that their other devices lack these
 * words, and trying again cannot change it.
 * A deleted card is said alone, a refusal included: no refusal can matter
 * once the card is gone, the deleted notice already says the words stay
 * here, and Send's own held reason says nothing can be sent. Two notices
 * over one box would say the same loss twice, one of them as an error.
 * Said over the box, as a refusal is (`Composer`'s `refused`), and read
 * whole: the words it speaks of then stay in sight beside it, the thread
 * giving way where the card is short. Under Send, a short card would scroll
 * the box under the held "To" row to show it. `null` otherwise.
 */
export function DraftNotKeptNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  if (draft.gone) {
    return (
      <p
        role="status"
        data-testid="draft-card-gone"
        data-composer-whole=""
        className="text-small text-muted-foreground"
      >
        This card was deleted, so this draft is no longer kept on the board.
        Your words are still here: copy them before you leave.
      </p>
    );
  }
  if (draft.archived !== null) {
    return (
      <p
        role="status"
        data-testid="draft-card-archived"
        data-composer-whole=""
        className="text-small text-muted-foreground"
      >
        {draft.archived}
      </p>
    );
  }
  if (draft.refused !== null) {
    const { at, reason, kind, held } = draft.refused;
    return (
      <div
        role="alert"
        data-tone="error"
        data-testid="draft-refused"
        data-composer-whole=""
        className="flex flex-col gap-1 rounded-md border border-destructive/50 p-3 text-body"
      >
        <p>{refusedLead(at, kind)}</p>
        <p>{REFUSED_LEFT[at](held)}</p>
        {/* Shut, so the alert says only what the person can act on. */}
        <details className="text-small text-muted-foreground">
          <summary className="cursor-pointer">Show the detail</summary>
          <span className="select-text [overflow-wrap:anywhere]">{reason}</span>
        </details>
      </div>
    );
  }
  return null;
}

/**
 * The board could not be reached for the last save, while the card still
 * keeps drafts: the text is kept here and saved once it can be. `null`
 * otherwise.
 */
export function DraftUnreachedNotice({
  draft,
}: {
  draft: BoardDraft;
}): ReactElement | null {
  const { unsaved } = draft;
  if (notKept(draft)) return null;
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
