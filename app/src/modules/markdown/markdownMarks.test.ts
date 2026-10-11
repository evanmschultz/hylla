// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  applyMark,
  MARKDOWN_MARKS,
  type MarkdownMark,
  markEdit,
} from "./markdownMarks";

/** The text after `mark`, with the selection shown as `[` and `]`. */
function withMarks(
  text: string,
  start: number,
  end: number,
  mark: MarkdownMark,
) {
  const e = markEdit(text, start, end, mark);
  const out = text.slice(0, e.from) + e.insert + text.slice(e.to);
  return `${out.slice(0, e.selectionStart)}[${out.slice(e.selectionStart, e.selectionEnd)}]${out.slice(e.selectionEnd)}`;
}

/** `text` with `[`..`]` marking the selection, as offsets. */
function sel(marked: string): [string, number, number] {
  const start = marked.indexOf("[");
  const end = marked.indexOf("]") - 1;
  return [marked.replace("[", "").replace("]", ""), start, end];
}

describe("markEdit", () => {
  it.each([
    ["bold", "say [loud] now", "say **[loud]** now"],
    ["italic", "say [soft] now", "say *[soft]* now"],
    ["code", "run [ls] now", "run `[ls]` now"],
    ["link", "see [docs] now", "see [docs]([]) now"],
    ["bold", "say [loud ]now", "say **[loud]** now"],
    ["bold", "a[]b", "a**[]**b"],
    ["italic", "a[]b", "a*[]*b"],
    ["code", "a[]b", "a`[]`b"],
    ["link", "a[]b", "a[[]]()b"],
  ] as const)("%s wraps %j", (mark, marked, want) => {
    const [text, s, e] = sel(marked);
    expect(withMarks(text, s, e, mark)).toBe(want);
  });

  it.each([
    ["heading", "[]", "### []"],
    ["list", "[]", "- []"],
    ["checkbox", "[]", "- [ ] []"],
    ["quote", "[]", "> []"],
    ["list", "one\n[two\nthree]", "one\n[- two\n- three]"],
    ["quote", "say [this]", "say \n[> this]"],
    ["heading", "Title[]", "Title\n### []"],
  ] as const)("%s starts lines: %j", (mark, marked, want) => {
    const [text, s, e] = sel(marked);
    expect(withMarks(text, s, e, mark)).toBe(want);
  });

  it("fences a selection of several lines as code", () => {
    const [text, s, e] = sel("x [a\nb] y");
    expect(withMarks(text, s, e, "code")).toBe("x \n```\n[a\nb]\n```\n y");
  });

  // DL-497: a key never changes text outside the selection.
  it("changes nothing outside the selection, for every key and selection", () => {
    const text = "One line.\nTwo **lines** here.\n\n- three";
    for (const mark of MARKDOWN_MARKS) {
      for (let s = 0; s <= text.length; s += 3) {
        for (let e = s; e <= text.length; e += 5) {
          const edit = markEdit(text, s, e, mark);
          expect([edit.from, edit.to]).toEqual([s, e]);
          const out = text.slice(0, edit.from) + edit.insert + text.slice(e);
          expect(out.slice(0, s)).toBe(text.slice(0, s));
          expect(out.slice(s + edit.insert.length)).toBe(text.slice(e));
          // The selected characters are all still there, in order.
          let at = 0;
          for (const ch of edit.insert) {
            if (ch === text.slice(s, e)[at]) at += 1;
          }
          expect(at, `${mark} ${s}..${e}`).toBe(e - s);
        }
      }
    }
  });
});

describe("applyMark", () => {
  it("writes into the box and leaves the selection on the text", () => {
    const box = document.createElement("textarea");
    document.body.append(box);
    box.value = "make this bold";
    box.focus();
    box.setSelectionRange(5, 9);
    expect(applyMark(box, "bold")).toBe("make **this** bold");
    expect([box.selectionStart, box.selectionEnd]).toEqual([7, 11]);
    box.remove();
  });
});
