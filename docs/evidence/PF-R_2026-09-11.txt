VERDICT: SUPPORTED

**Lens:** Opus research (supplement to PF-R). Graphify calls: 1. **HEAD `f17549bf55975f8bbe057522a75ff5f01267403b`** (from `git rev-parse HEAD`). `git diff --stat ed9b4e24…f17549bf -- .github app/.github app/package.json app/pnpm-lock.yaml app/pnpm-workspace.yaml rust-toolchain.toml` returned empty, so the baseline inventory still holds. Verification UTC: 2026-09-11T08:55:14Z. 72h cutoff: 2026-09-08T08:55:14Z. The baseline `docs/evidence/PF-R_PIN_LEDGER_2026-09-11.md` is kept whole; this adds only what the repaired record requires and the baseline does not have.

**Why SUPPORTED:** every occurrence in the workspace file and its lock mirror now has one disposition, backed by primary evidence. But the overrides' own WHY is **REFUTED**, so PF-I must decide Fork 1 below before any build.

## S1. Inventory: occurrences in app/pnpm-workspace.yaml and their lock rows

Whole file read (16 lines). Mapped against `app/pnpm-lock.yaml`:

| # | Source occurrence | Value | Lock mirror | Resolved `packages:` row | `snapshots:` row | Parent edge |
|---|---|---|---|---|---|---|
| W1 | pnpm-workspace.yaml:1 `minimumReleaseAge` | `4320` | not recorded in lock `settings:` (lock:3-5 holds only autoInstallPeers, excludeLinksFromLockfile) | — | — | policy |
| W2 | :2 `minimumReleaseAgeStrict` | `true` | not recorded | — | — | policy |
| W3 | :9 `overrides.react-grab` | `0.1.48` | lock:8 | 5246 `react-grab@0.1.48` | 11399 | react-scan snapshot 11446 |
| W4 | :10 `overrides.react-doctor` | `0.8.1` | lock:9 | 5236 `react-doctor@0.8.1` | 11367 | react-scan snapshot 11444 |
| W5 | :11 `overrides.deslop-js` | `0.8.1` | lock:10 | 3884 `deslop-js@0.8.1` | 9629 | react-doctor snapshot 11374 |
| W6 | :13 `allowBuilds.esbuild` | `true` | — | **none.** Only optional-peer mentions (lock:5288/5292 react-scan, 5886/5901 vite) | — | inert at this lock |
| W7 | :14 `allowBuilds.msgpackr-extract` | `false` | — | **none.** Zero mentions in the lock | — | inert |
| W8 | :15 `allowBuilds.msw` | `true` | — | **none.** Optional peer of `@vitest/mocker` (lock:3246/3249); transitivePeerDependencies (12158) | — | inert |
| W9 | :3-7 WHY comment | see S3 | — | — | — | — |

- `app/package.json` has no `pnpm` field and no overrides: `rg -e packageManager -e overrides -e onlyBuiltDependencies -e engines -e pnpm` hit only :7 and :8.
- Population check (`pfr2_count.py`): lock `packages:` = **1216**, `snapshots:` = **1218**. The baseline TSV has 1216 data rows. The difference is 0 in each direction, and all 3 override targets are present (TSV lines 661, 1017, 1019).
- **Combined population:** 1216 FE rows (baseline) + non-FE rows A1–I2 (baseline) + W1–W9 (this supplement). Every inventoried occurrence now has a disposition.

## S2. Primary evidence for the override chain

Source: `https://registry.npmjs.org/<name>`, full doc, fetched 2026-09-11T08:55:14Z (`pfr2_npm.py`). All values below are verbatim registry fields.

| Pkg | Current | Published (`time`) | dist-tags | Newest eligible stable (age h) | <72h | Deprecated | Advisories |
|---|---|---|---|---|---|---|---|
| react-grab | 0.1.48 | "2026-07-04T05:57:49.916Z" | `{"latest":"0.2.0",…}` | **0.2.0** "2026-08-16T09:37:09.209Z" (623.3) | [] | none | 0 |
| react-doctor | 0.8.1 | "2026-07-18T06:40:48.995Z" | `{"latest":"0.9.13",…}` | **0.9.13** "2026-09-02T04:39:08.662Z" (220.3) | [] | none | 0 |
| deslop-js | 0.8.1 | "2026-07-18T06:40:48.621Z" | `{"latest":"0.9.12"}` | **0.9.12** "2026-08-13T11:41:20.525Z" (693.2) | [] | none | 0 |
| react-scan (parent) | 0.5.7 | "2026-05-27T06:37:42.702Z" | `{"latest":"0.5.7"}` | 0.5.7. The only newer stable is 1.2.0, `deprecated: "bad release, use 0.5.0"` | [] | 1.2.0 only | 0 |

**Manifests (verbatim):**
- `react-scan@0.5.7` dependencies include `"react-doctor": "latest", "react-grab": "latest"`. These are **dist-tag specifiers, i.e. moving refs**. Without the overrides, resolution follows upstream `latest`.
- `react-doctor@0.8.1`: `"deslop-js": "0.8.1"`, an exact pin. **So override W5 is redundant while W4 holds.**
- `react-doctor@0.9.13` (current latest) no longer depends on deslop-js. It declares `"bippy": "^0.6.1"` and `"oxc-parser": "^0.146.0"`.
- `react-grab@0.2.0`: `"bippy": "^0.6.1"`.
- `react-doctor@0.9.12`: `"deslop-js": "0.9.12"`.
- `deslop-js@0.9.12`: `"oxc-parser": "^0.143.0"`.

**Advisories (two sources):**
- npm bulk: `POST https://registry.npmjs.org/-/npm/v1/security/advisories/bulk` at 2026-09-11T08:55:55Z. 9 names / 18 versions queried. 0 hits for react-scan, react-grab, @react-grab/cli, react-doctor, deslop-js, oxlint-plugin-react-doctor, bippy and oxc-parser, covering both current and candidate versions. **Positive control `lodash@4.17.15` returned 6** (e.g. GHSA-35jh-r3h4-6jhm "<4.17.21").
- GitHub: `gh api "/advisories?ecosystem=npm&affects=react-grab,react-doctor,deslop-js,react-scan,bippy,oxc-parser,lodash"` returned 11 GHSAs, **all lodash-family**, and 0 for the chain.

## S3. Reconciling the WHY comment (pnpm-workspace.yaml:3-7)

**Claim:** "react-grab@0.2.0 wants bippy@^0.6.1 (latest 0.6.0), and react-doctor@0.9.12 -> deslop-js wants oxc-parser@^0.143.0 (latest 0.139.0) … versions that were never published". **REFUTED.** Registry `time`:
- bippy `0.6.1` "2026-07-23T03:12:34.212Z". Current latest is `0.7.3` "2026-08-22T01:26:30.978Z".
- oxc-parser `0.143.0` "2026-08-03T13:47:35.546Z". Current latest is `0.149.0` "2026-09-07T14:52:52.826Z".

The overrides were added by commit `3a1f200f` at 2026-09-01T20:15:56-07:00 (2026-09-02T03:15:56Z). At that moment both "never published" versions had been out for more than 72h (about 41d and 29d). So the premise was false when written, not just stale now. The "versions and dependency ranges" half of the claim is **VERIFIED**: 0.2.0 does want ^0.6.1, and deslop-js 0.9.12 does want ^0.143.0.

The actual cause of the re-resolution failure is **UNVERIFIED — could not retrieve.** No resolution probe was run: `pnpm install` in any tree was outside what this dispatch allows, and running the pinned pnpm 11.9.0 means running a HIGH-advisory binary (baseline row P).

**The repo doc must be corrected to say:** the stated cause is false. It should state the real, probe-observed error, or remove the overrides.

**The trigger and log entry are ABSENT:**
- The only trigger ("when `react-scan` publishes a release whose transitive ranges resolve, drop the overrides…") lived in `docs/DEPENDENCIES.md` (`git show 3a1f200f`). That file is now deleted: `git ls-files --error-unmatch docs/DEPENDENCIES.md` fails.
- `rg -i "react-scan|react-grab|react-doctor|deslop|minimumReleaseAge|allowBuilds|pnpm-workspace"` over MVP_DECISIONS_LOG, DEFERRED, HANDOFF and HYLLA.md: exit 1. Positive control `rg -c DL-305 MVP_DECISIONS_LOG.md` = 1.
- So DL-305's migration left **no dated DL entry and no trigger** for W3–W8, and the pin comment has no trigger either.
- react-scan usage is dev-only (VERIFIED): `app/src/main.tsx:17-18` `if (import.meta.env.DEV && import.meta.env.VITE_REACT_SCAN === "true") { const { scan } = await import("react-scan");`

## S4. Policy settings, primary docs

Source: pnpm/pnpm.io `docs/settings/dependency-resolution.md` and `build.md` via `gh api …contents` (raw), docs HEAD `3ee79382…` (2026-09-10T20:14:08Z). These are docs for the latest pnpm, not pinned to 11.9.0; "Added in" lines establish that 11.9.0 has each key.
- minimumReleaseAge "Added in: v10.16.0" — "defines the minimum number of minutes that must pass after a version is published before pnpm will install it. This applies to **all dependencies**, including transitive ones." 4320 min = **72h**, matching HYLLA §2. VERIFIED.
- minimumReleaseAgeStrict "Added in: v11.0.0" — "When `true`, pnpm fails resolution instead." Default is already true when minimumReleaseAge is explicit, so W2 is redundant but harmless.
- trustLockfile "Added in: v11.3.0", "Default: **false**" — "`pnpm install` [re-applies] `minimumReleaseAge` … to every entry in the loaded lockfile." **Implication for PF-I:** any security bump younger than 72h would also need `minimumReleaseAgeExclude`. The baseline found none needed.
- allowBuilds "Added in: v10.26.0" — "A map of package matchers to explicitly allow (`true`) or disallow (`false`) script execution."
- overrides — "can only be set at the root of the project."
- **W6–W8 have no WHY, no trigger and no DL entry.** The entries date from `d97afc79` (2026-07-07 scaffold); minimumReleaseAge dates from `2a8c5161` (2026-07-12).

## S5. Dispositions for PF-I

| Row | Disposition |
|---|---|
| W1 minimumReleaseAge 4320 | CURRENT and conforms to the 72h rule. Owed: a WHY at the pin plus a DL entry. |
| W2 minimumReleaseAgeStrict true | CURRENT; redundant with the documented default. Owed: a WHY or removal (PF-I's choice). |
| W3 react-grab 0.1.48 | **HOLD-REASON-REFUTED.** Eligible candidate 0.2.0 (623.3h, 0 adv, not deprecated). → Fork 1 |
| W4 react-doctor 0.8.1 | **HOLD-REASON-REFUTED.** Eligible candidate 0.9.13 (220.3h, 0 adv). → Fork 1 |
| W5 deslop-js 0.8.1 | **REDUNDANT while W4 pins 0.8.1** (exact dep). Unneeded if W4 moves to 0.9.13, which drops deslop-js. Candidate 0.9.12 (693.2h). → Fork 1 |
| W6–W8 allowBuilds | INERT: no resolved package at this lock. Owed: a WHY or removal plus a DL entry. |
| Baseline TSV rows 661/1017/1019 | The hold text "react-scan@0.5.7 transitives declare unpublished versions" is **REFUTED** and must be replaced. The baseline §D item "UNVERIFIED" becomes **REFUTED** (S3). |
| Baseline react-scan row 1024 CURRENT | Holds, with a note: 1.2.0 exists but is deprecated ("bad release, use 0.5.0"). No publish since 2026-05-27 (`time.modified`), so the "react-scan upgrade" trigger may never fire. |

**Forks for the orchestrator (not picked here):**
1. **Override chain.** Either (a) bump the overrides to 0.2.0 / 0.9.13 and drop W5; (b) drop all three overrides, letting resolution float on react-scan's `latest` dist-tags, which is a moving ref and evades the 72h age check; or (c) keep them, re-deriving the true failure with an executed probe and recording the real error as the hold reason plus a DL entry. Each of (a)–(c) first needs an executed `pnpm install --lockfile-only` probe on a non-vulnerable pnpm (after baseline Fork 1). Only a builder or probe persona can run it. (b) conflicts with the moving-ref concern in baseline Fork 7.
2. **allowBuilds W6–W8.** Keep them as pre-authorization (with a WHY) or remove them as dead entries.

**Remaining UNKNOWNs** (carried from baseline; each blocks its own candidate as the GUARD requires): apt packages I2; setup-node@v6 SHA (reference-only workflow); pnpm 12 compatibility; the real override failure cause (S3).

## S6. Process
- The validation plan says to save evidence via `node.py comment`, but the dispatch forbids node.py. I made no node.py call and no repo write. Evidence is this text plus scratch scripts `pfr2_npm.py`, `pfr2_adv.py`, `pfr2_count.py` (same scratchpad as the baseline).
- **One denied attempt:** `rg -n "\"pnpm\"|overrides|…" app/package.json` was refused with "shell write into the repo denied". This is a gate false positive on the quoting. I reran it as `rg -e …` and it succeeded.
- One gh call failed on zsh glob expansion of an unquoted `?`; reran quoted.
- No instruction preferring shell I/O arrived this session.

## S7. Self-audit

| Claim | Backing call |
|---|---|
| HEAD f17549bf; pin inputs unchanged | `git rev-parse HEAD`; `git diff --stat ed9b4e24 f17549bf -- …` (empty) |
| W1–W9 values and line numbers | Read app/pnpm-workspace.yaml (full) |
| Lock mirror 7-10; rows 3884/5236/5246/9629/11367/11399/11432-11446 | Read lock 1-20, 310-317, 3882-3887, 5234-5289, 9627-9638, 11365-11454; `rg` for override rows |
| allowBuilds packages not resolved | `rg "esbuild\|msgpackr\|\bmsw\b"` over the lock → 7 hits, all peer/meta (Read 3238-3251, 5878-5903, 12148-12159) |
| 1216/1218; TSV parity 0/0 | `pfr2_count.py` |
| Baseline TSV rows | `rg` over pf_r_ledger.tsv |
| Registry times, dist-tags, manifests, deprecations | `pfr2_npm.py`; `pfr2_adv.py` (react-scan >0.5.7) |
| Advisories 0 with control | `pfr2_adv.py` bulk (lodash 6); `gh api /advisories` (lodash 11) |
| pnpm setting semantics | `gh api pnpm/pnpm.io contents` ×4 (settings.md, dependency-resolution.md ×2, build.md); docs commit via `gh api commits` |
| Override commit, time and trigger text; DEPENDENCIES.md deleted | `git log -- app/pnpm-workspace.yaml`; `git show 3a1f200f`; `git ls-files --error-unmatch` |
| No DL entry | `rg` exit 1 over four docs; control `rg -c DL-305` = 1 |
| allowBuilds/minimumReleaseAge origin commits | `git log -S` ×2 |
| react-scan dev-only | `rg` over app/src and vite.config.ts |
| package.json has no pnpm policy field | `rg -e …` on app/package.json |
| **UNVERIFIED** | the real re-resolution failure cause; whether 0.2.0/0.9.13 resolve under 72h-strict |

The findings are returned as text only; no file was written except scratch scripts under `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/`.
