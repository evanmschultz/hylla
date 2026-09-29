import axe from "axe-core";
import { expect } from "vitest";

/**
 * Rules that need layout and paint, which jsdom has none of. Switched off BY
 * NAME here and judged by the Playwright specs in a real browser.
 */
export const NEEDS_A_BROWSER = [
  "color-contrast",
  "link-in-text-block",
  "target-size",
];

const FIELDS = [
  "input:not([type=hidden]):not([type=button]):not([type=submit]):not([type=reset]):not([type=image])",
  "textarea",
  "select",
  '[contenteditable="true"]',
  '[role="combobox"]',
  '[role="switch"]',
  '[role="slider"]',
  '[role="textbox"]',
].join(", ");

/** Text an id list points at; blank when any id is missing or empty. */
function textOf(ids: string, doc: Document): string {
  return ids
    .split(/\s+/)
    .filter(Boolean)
    .map((id) => doc.getElementById(id)?.textContent?.trim() ?? "")
    .join(" ")
    .trim();
}

/**
 * Every field whose only name is its placeholder, its title or its current
 * value. Axe accepts all three, but a placeholder is gone once typing starts, a
 * title never shows on touch, and a dropdown named by its value announces
 * "30 seconds" with no hint of what it sets. A field is named by a label,
 * `aria-labelledby` or `aria-label`.
 */
export function unlabelledFields(root: Element): string[] {
  const doc = root.ownerDocument;
  return [...root.querySelectorAll<HTMLElement>(FIELDS)]
    .filter((el) => el.closest('[aria-hidden="true"], [hidden]') === null)
    .filter((el) => {
      if (el.getAttribute("aria-label")?.trim()) return false;
      const by = el.getAttribute("aria-labelledby");
      if (by && textOf(by, doc)) return false;
      const labels = (el as HTMLInputElement).labels;
      return ![...(labels ?? [])].some((l) => l.textContent?.trim());
    })
    .map((el) => {
      const hint =
        el.getAttribute("placeholder") ?? el.getAttribute("title") ?? "";
      return `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${hint ? ` "${hint}"` : ""}`;
    });
}

/**
 * The jsdom accessibility verdict: zero violations AND zero undecided, and no
 * field named only by its placeholder, title or value. An axe rule that could
 * not decide in jsdom has not judged anything, and a pass it never gave is not
 * a pass.
 */
export async function judge(root: Element): Promise<void> {
  const result = await axe.run(root, {
    rules: Object.fromEntries(
      NEEDS_A_BROWSER.map((id) => [id, { enabled: false }]),
    ),
  });
  const verdict = {
    violations: result.violations.flatMap((v) =>
      v.nodes.map((n) => `${v.id}: ${n.target.join(" ")} — ${v.help}`),
    ),
    incomplete: result.incomplete.flatMap((v) =>
      v.nodes.map(
        (n) =>
          `${v.id}: ${n.target.join(" ")} — ${n.any[0]?.message ?? n.none[0]?.message ?? v.help}`,
      ),
    ),
    unlabelled: unlabelledFields(root),
    judged: result.passes.length > 0,
  };
  expect(verdict, JSON.stringify(verdict, null, 2)).toEqual({
    violations: [],
    incomplete: [],
    unlabelled: [],
    judged: true,
  });
}
