import type {
  KanbanBoard,
  KanbanEntry,
  KanbanQuestion,
} from "@/lib/hylla/types";
import type { FinishedCommand } from "@/modules/terminal";
import privateWords from "./private-words.json";

/**
 * The author the desktop answers and comments as (`hylla_work::DEVELOPER`): a
 * question or comment it wrote is the developer's own, never news to them.
 */
export const DEVELOPER_AUTHOR = "developer";

/**
 * How often the desktop looks for board questions while the Notices setting
 * cannot be read, so a failed read never ends the loop. The shipped value
 * (`question_poll_ms` in `crates/hylla-settings/seed/notices.json`); a test
 * holds the two equal. A readable setting always wins.
 */
export const SHIPPED_QUESTION_POLL_MS = 5000;

/**
 * "45 s", "1 min 30 s", "3 min", "1 h 5 min": short and plain, to the nearest
 * second under ten minutes and the nearest minute after, so a minute and a
 * half never reads as "2 min".
 */
export function formatDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s} s`;
  if (s < 600) {
    const rest = s % 60;
    const whole = `${Math.floor(s / 60)} min`;
    return rest === 0 ? whole : `${whole} ${rest} s`;
  }
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  const rest = m % 60;
  return rest === 0 ? `${h} h` : `${h} h ${rest} min`;
}

/**
 * A command line's words as the shell splits them: quotes group, a
 * backslash escapes. A quoted assignment value is one word, so skipping it
 * cannot land inside the secret.
 */
function shellWords(line: string): string[] {
  const words: string[] = [];
  let word = "";
  let open = false;
  let quote: "'" | '"' | null = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote === "'") {
      if (c === "'") quote = null;
      else word += c;
    } else if (quote === '"') {
      if (c === '"') quote = null;
      else if (c === "\\" && i + 1 < line.length) word += line[++i];
      else word += c;
    } else if (c === "'" || c === '"') {
      quote = c;
      open = true;
    } else if (c === "\\" && i + 1 < line.length) {
      word += line[++i];
      open = true;
    } else if (/\s/.test(c)) {
      if (open) words.push(word);
      word = "";
      open = false;
    } else {
      word += c;
      open = true;
    }
  }
  if (open) words.push(word);
  return words;
}

/** `NAME=value`: what the shell hands the program, often a secret. */
const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;
/** A program name as a notice may show it; anything else is not named. */
const PLAIN_PROGRAM = /^[A-Za-z0-9._+-]{1,64}$/;

/**
 * The program a command line runs, without a path. What the line sets before
 * it (`TOKEN=… gh`, `env -i TOKEN=… make`) is skipped, never shown: a notice
 * shows on a locked screen, stays in Notification Center and reaches the
 * phone. A first word that is not a plain name gives none.
 */
export function programName(command: string | null): string | null {
  const words = shellWords(command ?? "");
  let i = 0;
  const skipAssignments = () => {
    while (i < words.length && ASSIGNMENT.test(words[i])) i += 1;
  };
  skipAssignments();
  if (words[i] === "env" || words[i]?.endsWith("/env")) {
    i += 1;
    while (i < words.length && words[i].startsWith("-")) i += 1;
    skipAssignments();
  }
  const program = words[i]?.split("/").pop();
  return program && PLAIN_PROGRAM.test(program) ? program : null;
}

/**
 * The only words a private tab's system notice carries. The desktop reads the
 * same file (`private_title` in `src-tauri/src/notices/mod.rs`) and refuses
 * any other words for a private tab.
 */
export const PRIVATE_TITLE: {
  attention: string;
  long_command: string;
  agent_finished: string;
} = privateWords;

/** What leaves the app for a private tab: its fixed words and nothing else. */
export function privateNotice(kind: "attention" | "long_command"): {
  title: string;
  body: string;
} {
  return { title: PRIVATE_TITLE[kind], body: "" };
}

/**
 * What a finished command's notice says. For a private tab, what leaves the
 * app is `privateNotice` instead; the app itself still names it.
 */
export function commandNotice(
  c: FinishedCommand,
  tabTitle: string,
): { title: string; body: string; label: string; failed: boolean } {
  const program = programName(c.command);
  const what = program ?? "A command";
  const failed = c.exitCode !== null && c.exitCode !== 0;
  return {
    title: failed ? `${what} failed` : `${what} finished`,
    body: `${formatDuration(c.durationMs)} · ${tabTitle}`,
    label: program ?? "Command",
    failed,
  };
}

/**
 * Which open questions, or which comments, are news. What is on the board at
 * launch is there already, so the first read is only a baseline — unless a
 * read failed before it, when one written meanwhile would hide in the
 * baseline, so every one counts as new.
 */
export function newItems<T extends { id: string }>(
  open: T[],
  known: Set<string> | null,
  failedBeforeBaseline: boolean,
): T[] {
  if (known === null && !failedBeforeBaseline) return [];
  const seen = known ?? new Set<string>();
  return open.filter((q) => !seen.has(q.id));
}

/**
 * How many ids no longer on the board stay known. An archived card leaves the
 * board as a deleted one does, and what was known on it must outlast the
 * archive, so a restore brings nothing old back as news. The bound keeps a
 * deleted card's ids from piling up.
 */
export const GONE_KEPT = 5000;

/**
 * `ids`, oldest first, less the oldest of those absent from `live` beyond
 * `GONE_KEPT`.
 */
export function keepRecentGone(
  ids: Iterable<string>,
  live: ReadonlySet<string>,
): string[] {
  const all = [...ids];
  let over = all.filter((id) => !live.has(id)).length - GONE_KEPT;
  if (over <= 0) return all;
  return all.filter((id) => {
    if (live.has(id) || over === 0) return true;
    over -= 1;
    return false;
  });
}

/** What is known after a read: what is there now, and what went, bounded. */
export function knownAfter(
  known: Set<string> | null,
  now: readonly { id: string }[],
): Set<string> {
  const live = new Set(now.map((item) => item.id));
  return new Set(keepRecentGone(new Set([...(known ?? []), ...live]), live));
}

/**
 * The questions, comments and adds of the developer on a card in a column
 * that is the person's alone. A notice about one would carry a draft's words off the desktop, to
 * a phone's lock screen among other places (DL-574 item 3, DL-648).
 */
export function onPrivateCards(board: KanbanBoard): Set<string> {
  const own = new Set(
    board.columns.filter((c) => c.private === true).map((c) => c.name),
  );
  const ids = new Set<string>();
  for (const card of [...board.cards, ...board.free_cards]) {
    if (!own.has(card.column)) continue;
    for (const q of card.questions) ids.add(q.id);
    for (const c of card.comments) ids.add(c.id);
    for (const e of card.history ?? []) if (addsDeveloper(e)) ids.add(e.id);
  }
  return ids;
}

/** Every question on the board still waiting for the developer. */
export function openQuestions(board: KanbanBoard): KanbanQuestion[] {
  return [...board.cards, ...board.free_cards]
    .flatMap((card) => card.questions)
    .filter((q) => q.answers.length === 0 && q.author !== DEVELOPER_AUTHOR);
}

/** What a desktop notice heads a comment with; the phone's push says the same. */
export const COMMENT_HEADING = "New comment on a card";

/** One comment someone other than the developer wrote, with the card it is on. */
export type BoardComment = { id: string; author: string; card: string };

/** Every comment on the board someone other than the developer wrote. */
export function othersComments(board: KanbanBoard): BoardComment[] {
  return [...board.cards, ...board.free_cards].flatMap((card) => {
    const name = "title" in card ? card.title : card.step_key;
    return card.comments
      .filter((c) => c.author !== DEVELOPER_AUTHOR)
      .map((c) => ({ id: c.id, author: c.author, card: name }));
  });
}

/**
 * What a notice heads an add of the developer to a card with. Being added is
 * the card arriving, never a comment.
 */
export const ADDED_HEADING = "You were added to a card";

/**
 * Whether `entry` is a recipients change someone else made that adds the
 * developer (its `change.added` names him). Only these reach him as news: he
 * knows what he changed himself.
 */
export function addsDeveloper(entry: KanbanEntry): boolean {
  if (entry.author === DEVELOPER_AUTHOR) return false;
  if (entry.change?.action !== "recipients") return false;
  const added: unknown = entry.change.added;
  return Array.isArray(added) && added.includes(DEVELOPER_AUTHOR);
}

/** One add of the developer to a card, by its history line's id. */
export type BoardAdd = {
  id: string;
  author: string;
  card: string;
  cardId: string;
};

/** Every line on the board that adds the developer to a card. */
export function developerAdds(board: KanbanBoard): BoardAdd[] {
  return [...board.cards, ...board.free_cards].flatMap((card) => {
    const name = "title" in card ? card.title : card.step_key;
    return (card.history ?? []).filter(addsDeveloper).map((e) => ({
      id: e.id,
      author: e.author,
      card: name,
      cardId: card.id,
    }));
  });
}
