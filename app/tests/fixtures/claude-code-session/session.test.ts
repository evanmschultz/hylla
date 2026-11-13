import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { readClaudeCodeSession, sessionText } from "./session";

// The recording was made on the developer's machine. Nothing that names him,
// his machine, his account or his plan may be in it. The two words that would
// are held here as their SHA-256 only, so this file does not hold them either.
const PRIVATE_WORDS = new Set([
  // The home folder's name.
  "fe6c85e4ff14ca1bbf456b54207edc782b38bb31a1781e3f213392c2eb93c496",
  // The plan's name.
  "425ed264c86619b9975b134ea3aeddc0f9618662aa247d1bc519b7d6925aa3dc",
]);

const PRIVATE_PATTERNS: [string, RegExp][] = [
  ["a home folder", /\/Users\//],
  ["a home folder in a dashed path", /-Users-/],
  ["a per-user temp folder", /claude-\d+/],
  ["an e-mail address or an @ name", /@/],
  [
    "a UUID-like id",
    /[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}/i,
  ],
  ["the plan's credits offer", /credits|clau\.de/i],
  ["a scratch folder", /scratchpad/i],
];

const sha256 = (w: string) => createHash("sha256").update(w).digest("hex");

describe("the recorded Claude Code session", () => {
  const rec = readClaudeCodeSession();
  const text = sessionText(rec);

  it("is a whole recording: 100 by 40, frames in time order, mouse taken", () => {
    expect([rec.cols, rec.rows]).toEqual([100, 40]);
    expect(rec.frames.length).toBeGreaterThan(100);
    const times = rec.frames.map((f) => f.ms);
    expect(times).toEqual([...times].sort((a, b) => a - b));
    expect(text).toContain("\x1b[?1003h");
    expect(text).toContain("\x1b[?1006h");
    expect(text).toContain("Count from 1 to 300");
  });

  it.each(PRIVATE_PATTERNS)("holds no %s", (_what, pattern) => {
    expect(text.match(pattern)?.[0] ?? null).toBeNull();
  });

  it("holds neither private word, in any case, between any marks", () => {
    const found = new Set<string>();
    for (const word of text.toLowerCase().split(/[^a-z0-9]+/)) {
      if (PRIVATE_WORDS.has(sha256(word))) found.add(word);
    }
    // Found words are not printed: the count alone fails the check.
    expect(found.size).toBe(0);
  });
});
