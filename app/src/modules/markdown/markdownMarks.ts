/**
 * The Markdown a key on the phone's keyboard bar writes into a box (DL-497).
 * A key wraps the selection in its marks, or starts each selected line with
 * its prefix. With nothing selected it puts the marks in with the caret
 * between them, ready to type into.
 *
 * Nothing outside the selection changes: marks go in at the selection's two
 * edges and inside it, and nowhere else. A prefix that would land mid-line
 * starts a new line at the selection instead of reaching back to the line's
 * start, which is outside it.
 */

export type MarkdownMark =
  | "bold"
  | "italic"
  | "heading"
  | "list"
  | "checkbox"
  | "code"
  | "link"
  | "quote";

/** Every mark, in the order the bar shows them. */
export const MARKDOWN_MARKS: readonly MarkdownMark[] = [
  "bold",
  "italic",
  "heading",
  "list",
  "checkbox",
  "code",
  "link",
  "quote",
];

/** One key's change to the text, and the selection after it. */
export interface MarkEdit {
  /** The span of the old text that is replaced: always the selection. */
  from: number;
  to: number;
  /** What replaces it. */
  insert: string;
  /** The selection afterwards, in the new text. */
  selectionStart: number;
  selectionEnd: number;
}

/** Marks that go on both sides of the selection. */
const WRAP: Partial<Record<MarkdownMark, string>> = {
  bold: "**",
  // `*`, not `_`: an underscore inside a word is not emphasis in CommonMark,
  // so part of a word could not be made italic.
  italic: "*",
  code: "`",
};

/** Marks that start a line. */
const PREFIX: Partial<Record<MarkdownMark, string>> = {
  heading: "### ",
  list: "- ",
  checkbox: "- [ ] ",
  quote: "> ",
};

/** Whether `at` is the start of a line in `text`. */
function lineStart(text: string, at: number): boolean {
  return at === 0 || text[at - 1] === "\n";
}

/** Whether `at` is the end of a line in `text`. */
function lineEnd(text: string, at: number): boolean {
  return at === text.length || text[at] === "\n";
}

/**
 * The edit `mark` makes to `text` with `start`..`end` selected.
 *
 * Spaces at either end of the selection stay outside the wrapping marks, where
 * they leave the Markdown valid: `**word **` is not bold.
 */
export function markEdit(
  text: string,
  start: number,
  end: number,
  mark: MarkdownMark,
): MarkEdit {
  const from = Math.min(start, end);
  const to = Math.max(start, end);
  const selected = text.slice(from, to);

  const prefix = PREFIX[mark];
  if (prefix !== undefined) {
    const lead = lineStart(text, from) ? "" : "\n";
    const insert =
      lead +
      selected
        .split("\n")
        .map((line) => prefix + line)
        .join("\n");
    return {
      from,
      to,
      insert,
      selectionStart:
        selected === "" ? from + insert.length : from + lead.length,
      selectionEnd: from + insert.length,
    };
  }

  if (mark === "link") {
    const insert = `[${selected}]()`;
    // Into the brackets when there is no text yet, else into the address.
    const caret = selected === "" ? from + 1 : from + insert.length - 1;
    return { from, to, insert, selectionStart: caret, selectionEnd: caret };
  }

  if (mark === "code" && selected.includes("\n")) {
    const lead = lineStart(text, from) ? "" : "\n";
    const trail = lineEnd(text, to) ? "" : "\n";
    const open = `${lead}\`\`\`\n`;
    const insert = `${open}${selected}\n\`\`\`${trail}`;
    return {
      from,
      to,
      insert,
      selectionStart: from + open.length,
      selectionEnd: from + open.length + selected.length,
    };
  }

  const marks = WRAP[mark];
  if (marks === undefined) throw new Error(`no Markdown for ${mark}`);
  const before = selected.length - selected.trimStart().length;
  const core = selected.trim();
  const after = selected.length - before - core.length;
  const insert =
    selected.slice(0, before) +
    marks +
    core +
    marks +
    selected.slice(selected.length - after);
  const inner = from + before + marks.length;
  return {
    from,
    to,
    insert,
    selectionStart: inner,
    selectionEnd: inner + core.length,
  };
}

/**
 * Applies `mark` to `box`'s selection, as typing would: through the editing
 * command where the engine has one, so the change is one step of the box's
 * own undo, else by replacing the span directly.
 *
 * @returns the box's text afterwards, for a controlled box's state
 */
export function applyMark(
  box: HTMLTextAreaElement,
  mark: MarkdownMark,
): string {
  const edit = markEdit(box.value, box.selectionStart, box.selectionEnd, mark);
  box.setSelectionRange(edit.from, edit.to);
  const typed =
    typeof document.execCommand === "function" &&
    document.activeElement === box &&
    document.execCommand("insertText", false, edit.insert);
  if (!typed) box.setRangeText(edit.insert, edit.from, edit.to);
  box.setSelectionRange(edit.selectionStart, edit.selectionEnd);
  return box.value;
}
