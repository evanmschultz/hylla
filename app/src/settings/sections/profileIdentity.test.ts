/**
 * `profileIdentity` reduces a typed profile to the key `ProfileName::parse`
 * stores (`crates/hylla-settings/src/profile_name.rs`).
 *
 * ⚠ NO GATE RUNS THIS FILE. `pnpm test` (vitest) is in neither the local
 * gate's pre-push recipe nor hosted CI, so treat it as a local check, never as
 * evidence. The gated proof of the same property is
 * `app/tests/e2e/settings-prompts.spec.ts` —
 * `a decomposed spelling of an existing profile cannot clobber it` — which
 * drives the real form against the live backend and is therefore the only
 * place the two runtimes are compared at all.
 */

import { describe, expect, it } from "vitest";
import { profileIdentity } from "./PromptTemplatesSection";

describe("profileIdentity", () => {
  /** The case macOS produces on ordinary input, hence the one that matters. */
  it("composes before trimming, as ProfileName::parse orders it", () => {
    expect(profileIdentity("  cafe\u{301}-notes ")).toBe("caf\u{e9}-notes");
  });

  /** A space-only name keys no profile on either side. */
  it("reduces a whitespace-only name to nothing", () => {
    expect(profileIdentity("   ")).toBe("");
  });

  /**
   * Over-trim guard: a zero-width character is not `White_Space` on either
   * runtime, so it survives here and the backend is left to refuse it.
   */
  it("keeps characters neither runtime calls whitespace", () => {
    expect(profileIdentity("\u{200b}papers")).toBe("\u{200b}papers");
  });
});
