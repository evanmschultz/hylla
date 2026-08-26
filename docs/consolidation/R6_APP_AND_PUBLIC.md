# R6 — app/ and public-facing docs

> Researched by `cas_research`, transcribed by the orchestrator — that persona holds no
> `Write`/`Edit`. Misrouted dispatch, orchestrator's error.

## Enumeration trap, and my dispatch had it backwards

```
git ls-files "app/**/*.md"      -> 9    git's ** does NOT match depth-1. WRONG.
git ls-files app | grep '\.md$' -> 18   authoritative
```

**18 tracked `app/**` markdown files.** The dispatch suggested the 9-result command.

## app/ verdicts — decision rule is mechanical

`rg -i "hylla|DL-111" app --glob '*.md'` hits in exactly 8 files, zero in the other 10.
**"All of app/ is vendored" is refuted a third time.**

| verdict | n | files |
|---|---|---|
| HYLLA-AUTHORED | 4 | `AGENTS.md`, `CLAUDE.md`, `VENDORED_FROM.md`, `assets/brand/README.md` |
| MIXED | 4 | `README.md`, `CONTRIBUTING.md`, `ROADMAP.md`, `TERAX.md` |
| VENDORED | 10 | `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/PULL_REQUEST_TEMPLATE.md`, `docs/README.md`, the five `docs/architecture/*.md`, `docs/contributing/testing.md` |

## The five that matter

1. **`docs/dep-digests/bage.md` documents `v0.7.0`; `Cargo.toml:43` pins `v0.8.4`** — and the digest
   calls itself "current, verified 2026-07-07". **Three production-adjacent call sites point readers
   at it**: `Cargo.toml:42`, `crates/hylla-model/src/locator.rs:169`,
   `crates/hylla-ingest/src/builder/ids.rs:5`. HYLLA.md §7 mandates reading the bage contract at the
   PINNED tag. Highest-consequence row in the slice.
2. **`app/AGENTS.md:1` orders agents to "obey `../AGENTS.md`" — that file does not exist.** Deleted
   in `6ac05f3f` (97 lines); HYLLA.md's header forbids recreating it. A live directive whose only
   satisfaction is a forbidden act.
3. **`app/TERAX.md:126` is byte-false about the shipped AI tool surface — and it is the declared
   authority over the doc that is correct.** TERAX lists `fs_search`/`fs_grep`/`rename`/`delete` and
   omits `edit`/`multi_edit`. Real: `tools/edit.ts:123,161`, `tools/search.ts:47,115`,
   `tools/fs.ts:22,122,150,201`; zero `rename`/`delete`/`fs_search`/`fs_grep` exist.
   `app/docs/architecture/security-model.md:44-48` has it **right** — but `security-model.md:3` and
   `app/docs/README.md:5` both say "if anything conflicts, `TERAX.md` wins". **The precedence rule
   points at the wrong document.**
4. **Root `README.md` and `SECURITY.md` read as internal audit transcripts.** `README.md:100-105`,
   `:108-109`, `:111-115` carry inline `*(Corrected 2026-08-09: …)*` blocks; `SECURITY.md:44-49`,
   `:61-78`, `:85-94` carry "REMOVED as an outward claim", "NOT TRUE AND REMOVED", and embedded `rg`
   commands. HYLLA.md §8 extends the no-history rule to every `.md`. **Every correction's CONTENT is
   accurate and load-bearing — the fix is to state the true thing, not delete the finding.**
5. **`app/assets/brand/README.md` is the repo's only rights record for proprietary artwork** —
   `:37-47` asserts Hylla, Inc. ownership, dated authorization (2026-07-26), and explicitly that
   "The repository's Apache-2.0 software license is not asserted as a public third-party license for
   this artwork." Sitting inside a vendored Apache-2.0 fork tree. **Never DELETE**; arguably belongs
   where a consolidation sweep cannot mistake it for terax boilerplate.

## Outward-facing overclaims, ranked by what a stranger hits first

1. **`SECURITY.md:5` and `CODE_OF_CONDUCT.md:24` both route to `‹CONTACT-ADDRESS-TBD›`.**
   Self-labelled, but a security policy with no inbox blocks public release.
2. **`SECURITY.md:39-40` + `CONTRIBUTING.md:43-44` advertise the 70% coverage floor as a merge gate**;
   `xtask/src/main.rs:138-145` degrades it to a reported SKIP. CONTRIBUTING states **both answers in
   one sentence** — "REPORTED SKIP … not hard" immediately followed by "**(hard fail)**". Botched
   edit, both halves live.
3. **`README.md:67-69`** presents superseded pre-CS1 concept identity as deliberate design;
   `MVP_DECISIONS_LOG.md:2624-2626` calls it "a bounded pre-CS1 implementation … not sufficient
   semantic identity", and `crates/hylla-concept/src/sense.rs` ships the replacement.
4. **`README.md:158`** calls `CLAUDE.md` "project constitution" — it is 10 bytes, `@HYLLA.md`.
5. **`README.md:141`** lists coverage unconditionally in the gate description.

**Nothing found where the README claims a feature that is orphaned in code AND unqualified** —
`README.md:100-115` already discloses the sampling gap, the fork, and the unwired vector read. That
disclosure is right; only its changelog FORM is wrong.

## Notable KEEPs

`packaging/lagom/README.md` — planning claims at `:20` and `:82-87`, but they are fail-closed
warnings on a shipped asset, load-bearing where they sit ·
`crates/hylla-harness/tests/fixtures/PROVENANCE.md` — fixture provenance next to its fixtures;
correct location, do not consolidate away · `docs/ARTICLES.md` — LIVE, cited by `SECURITY.md:48`,
`HANDOFF.md:648`, `CASCADE_METHODOLOGY.md:541,777,876` · `app/docs/**` (10 vendored) — accurate about
`app/`, no Hylla claims, exclude from Hylla consolidation.

## Unsettled — rulings owed

- **`app/ROADMAP.md:100-123`** — the `## Planned` backlog is *upstream Terax's* (SSH, inline
  suggestions, TS→Rust), and `:3-4` says so. Does a hard fork keep a 24-item roadmap for a product it
  is not building? **ASK.**
- **`app/README.md:2`** — `alt="Hylla mark"` over `public/logo.png` (3.1K, exists) under an
  `<h1>Terax</h1>`. PNG bytes not decoded. Either answer is a branding defect. **UNVERIFIED.**
- **`docs/research/PAPER_PARSING_RESEARCH.md`** — cites `MVP_BUILD_PLAN.md` as its commissioning
  authority; that file does not exist. Its §7 OPEN QUESTIONS are **not mirrored into DEFERRED.md**
  (`rg -ni "paper.parsing|chunk overlap|grobid|docling" docs/DEFERRED.md` = zero). A finished artifact
  holding live open questions nothing else tracks. **ASK.**
- **`docs/evidence/VENDOR_TERMS_cc-legal_2026-08-09.md`** — zero inbound references, yet `:39` is the
  sole primary evidence for DL-140's "NEVER `claude -p` or `ANTHROPIC_API_KEY`". Orphaned evidence
  for a live rule. **ASK.**

## Researcher self-audit

Every claim above is backed by a named tool call. Explicitly UNVERIFIED and not asserted:
`app/public/logo.png` byte content · `docs/ARTICLES.md`'s own count of 21 (the file says re-run it) ·
whether `rename`/`delete` tools ever existed upstream (absence established in current bytes only).
