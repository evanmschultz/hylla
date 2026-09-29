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

/**
 * The jsdom accessibility verdict: zero violations AND zero undecided. An axe
 * rule that could not decide in jsdom has not judged anything, and a pass it
 * never gave is not a pass.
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
    incomplete: result.incomplete.map((v) => v.id),
    judged: result.passes.length > 0,
  };
  expect(verdict, JSON.stringify(verdict, null, 2)).toEqual({
    violations: [],
    incomplete: [],
    judged: true,
  });
}
