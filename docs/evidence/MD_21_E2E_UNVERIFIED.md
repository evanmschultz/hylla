# MD-21's e2e number is UNVERIFIED, and it is recorded as unverified rather than accepted

The builder's final e2e run reported **486 selected · 97 passed · 327 failed · 23 skipped · 39 did
not run**, and attributed **318 of the 327** to a known Chromium Mach-port denial in its sandbox.

**That attribution is plausible and is NOT evidence.** A lens or builder executing inside the codex
sandbox carries that sandbox's environment into every result — the same class that produced a false
RED once already, where a suite reported failures inside the sandbox and ran fully green on the
identical tree outside it. A sandbox-attributed failure is a claim about the environment, and the
only instrument that settles it is a run in ours.

**Nine failures are unaccounted for even by the builder's own arithmetic** (327 − 318). Those are not
explained by the Mach-port story and must not be folded into it.

## What IS verified, in the orchestrator's environment

- `cargo nextest run -p hylla-test-support` → **30 run, 30 passed, 0 skipped**.
- `pnpm exec tsc --noEmit -p tsconfig.e2e.json` → exit 0.
- Writes confined to the three declared paths, confirmed from the `file_change` stream:
  `app/playwright.config.ts`, `app/tests/e2e/fixtures/embedding-declaration.json`,
  `crates/hylla-test-support/src/fixtures.rs`.
- The emitter-side falsifier was run and observed RED on
  `fixtures::tests::playwright_embedding_declaration_matches_emitter`, and the control probe exits 1
  with `CorpusWidthUnresolved`.

## What is owed before this droplet closes

`step e2e` from the §2.1 recipe, run HERE, on a quiet tree. Until then MD-21's e2e clause is
UNDISCHARGED — not failed, not passed. Its build-QA proof lens must treat the builder's 327 as an
unverified claim and re-run the tier itself, and its falsification lens should attack the attribution
directly: if the Mach-port story is right, the same 318 fail identically on an unmodified tree.

*Falsifiable: an e2e run here showing materially fewer than 318 Mach-port failures on an unmodified
tree; any of the 9 residual failures tracing to `playwright.config.ts` or the new fixture.*
