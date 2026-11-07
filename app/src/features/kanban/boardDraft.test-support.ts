import type {
  DraftTarget,
  KanbanBoard,
  KanbanDraft,
  LinkRequest,
} from "@/lib/hylla";

/**
 * A board with one column and no cards, for a test whose board reader runs
 * only so that an open draft box hears each read, as the board page's does.
 */
export function emptyBoard(): KanbanBoard {
  return {
    columns: [{ name: "todo", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [],
    person: "developer",
    recipients_default: [],
  };
}

/** Each draft store's state, by the `hylla_draft_get` answer it handed out. */
const stamps = new WeakMap<object, () => string>();

/**
 * What the draft store behind `get` holds now, so a test's desktop moves its
 * board mark when a draft is written, as the desktop's does; `undefined` for
 * an answer no `DraftBoard` handed out.
 */
export function draftsStamp(get: unknown): (() => string) | undefined {
  return typeof get === "function" ? stamps.get(get) : undefined;
}

/**
 * The desktop's draft store as a test's desktop answers it, keeping the rule
 * `hylla_work`'s own (`crates/hylla-work/tests/drafts.rs` proves it on a real
 * `work.db`): a save or removal names the version it was read at, and one
 * another device overtook is answered `stale` with what is there now.
 */
export class DraftBoard {
  private readonly kept = new Map<string, KanbanDraft>();
  private next = 0;
  /** Set to make every call fail as a dropped link does. */
  away = false;
  /** Set once the card is deleted: its drafts went with it. */
  gone = false;
  /** Set while the card is archived: a save is refused, nothing written. */
  archived = false;
  /**
   * Set to refuse every save in these words, as the desktop refuses one it
   * read: its error body marked `draft_refused` (`hylla_fe_api`'s
   * `DraftApiError::wire_body`), nothing written.
   */
  refusal: string | null = null;
  /** As `refusal`, for every read of a draft. */
  readRefusal: string | null = null;
  /** As `refusal`, for every removal of a draft. */
  clearRefusal: string | null = null;
  /**
   * The kind every refusal above names on the wire (`refusal_kind`, from
   * `hylla_fe_api`'s `DraftApiError::wire_body`); `null` sends none, as a
   * host that names no kind does.
   */
  refusalKind: string | null = null;

  /** A refusal's error body in `words`, as the desktop sends it. */
  private refused(words: string): Record<string, unknown> {
    return {
      error: words,
      draft_refused: true,
      ...(this.refusalKind !== null ? { refusal_kind: this.refusalKind } : {}),
    };
  }

  /** Removes a draft, as another device does once it sends it. */
  deleteDraft(target: DraftTarget): void {
    this.kept.delete(DraftBoard.key(target));
  }

  /** Deletes the card, as another device does: its drafts go with it. */
  deleteCard(): void {
    this.gone = true;
    this.kept.clear();
  }

  private static key(t: DraftTarget): string {
    return `${t.card_id}|${t.question_id ?? ""}`;
  }

  private check(): void {
    if (this.away) throw new Error("the link to the computer is down");
  }

  /** What another device saved, as if it saved it just now. */
  put(
    target: DraftTarget,
    text: string,
    to: string[] = [],
    links: LinkRequest[] = [],
  ): KanbanDraft {
    const draft: KanbanDraft = {
      ...target,
      text,
      to,
      // The desktop leaves out a draft's links when it has none.
      ...(links.length > 0 ? { links } : {}),
      version: `v${++this.next}`,
      at: new Date(Date.UTC(2026, 9, 26, 12, 0, this.next)).toISOString(),
    };
    this.kept.set(DraftBoard.key(target), draft);
    return draft;
  }

  /** The draft kept for `target`, or undefined. */
  read(target: DraftTarget): KanbanDraft | undefined {
    return this.kept.get(DraftBoard.key(target));
  }

  /** The three commands, as `desktop()` takes answers. */
  answers(): Record<string, (args: Record<string, unknown>) => unknown> {
    const target = (r: Record<string, unknown>): DraftTarget => ({
      card_id: r.card_id as string,
      ...(typeof r.question_id === "string"
        ? { question_id: r.question_id }
        : {}),
    });
    const get = ({ request }: Record<string, unknown>) => {
      this.check();
      if (this.readRefusal !== null) {
        throw this.refused(this.readRefusal);
      }
      return this.read(target(request as Record<string, unknown>)) ?? null;
    };
    // Archiving or deleting the card is a write as well as a draft's own.
    stamps.set(get, () =>
      JSON.stringify([
        [...this.kept.entries()].map(([k, d]) => [k, d.version]),
        this.gone,
        this.archived,
      ]),
    );
    return {
      hylla_draft_get: get,
      hylla_draft_save: ({ request }) => {
        this.check();
        const r = request as Record<string, unknown>;
        if (this.gone) return { outcome: "gone" };
        if (this.refusal !== null) {
          throw this.refused(this.refusal);
        }
        // The words `hylla_work::DraftError::Archived` says, as the desktop
        // answers them (`crates/hylla-fe-api/src/drafts.rs` proves the wire).
        if (this.archived) {
          return {
            outcome: "archived",
            message: "This card is archived. Unarchive it to keep writing.",
          };
        }
        const t = target(r);
        const now = this.read(t);
        if ((r.base ?? null) !== (now?.version ?? null)) {
          return now === undefined
            ? { outcome: "stale" }
            : { outcome: "stale", current: now };
        }
        return {
          outcome: "saved",
          draft: this.put(
            t,
            r.text as string,
            (r.to as string[]) ?? [],
            (r.links as LinkRequest[]) ?? [],
          ),
        };
      },
      hylla_draft_clear: ({ request }) => {
        this.check();
        if (this.clearRefusal !== null) {
          throw this.refused(this.clearRefusal);
        }
        const r = request as Record<string, unknown>;
        const t = target(r);
        const now = this.read(t);
        if (now === undefined) return { outcome: "cleared" };
        if (now.version !== r.base) return { outcome: "stale", current: now };
        this.kept.delete(DraftBoard.key(t));
        return { outcome: "cleared" };
      },
    };
  }
}
