VERDICT: SUPPORTED

Lens: Opus research node (PF-R). Inventory HEAD `ed9b4e24004e78efe0b68af1204e09cbb0bb1f3b`. HEAD moved to `5e444357574b421b54f645c89daaca27c1e8ddf7` mid-session; `git diff --stat ed9b4e24 5e444357 -- .github app/.github app/package.json app/pnpm-lock.yaml app/pnpm-workspace.yaml rust-toolchain.toml` was empty, so the ledger holds at both. Verification ran 2026-09-11T08:21Z to 08:34Z. The 72h cutoff is verification time minus 72h (FE rows: 2026-09-08T08:21:31Z). PF-V must recompute at bump time.

Input hashes (sha256): `app/pnpm-lock.yaml 8163660e…355a` · `app/package.json 64e2da80…67d7` · `app/pnpm-workspace.yaml 403556af…a6` · `rust-toolchain.toml 447440f5…eb` · `ci.yml 77e60ed6…d` · `release.yml 2aae74ee…31` · `coverage.yml a0aa57e3…82`.

**What needs acting on first:**
1. **pnpm is on a vulnerable version.** The `packageManager` pin `pnpm@11.9.0` has three HIGH advisories; the fix is 11.11.0 or later.
2. **vitest needs 4.1.11.** The direct dev dependency `vitest@4.1.9` has GHSA-82fw-gwwq-j7x9.
3. **15 transitive packages have advisories.** 13 resolve by re-resolving the lockfile; `@vitest/mocker` follows the vitest bump, and `@ai-sdk/provider-utils` follows the in-spec `@ai-sdk/*` bumps (details in section E).
4. **Five action majors still run on node20:** setup-node@v4, pnpm/action-setup@v4, upload-artifact@v4, download-artifact@v4 and action-gh-release@v2. The `@v4` tag of pnpm/action-setup points at v4.3.0 (node20), while v4.4.0 moved to Node 24.
5. **A floating tag currently resolves to a release younger than 72h.** `taiki-e/install-action@v2` points at v2.87.10, published 16.6h ago.
6. **The release workflow's pnpm step looks broken.** `release.yml` runs `pnpm/action-setup@v4` with no input; the default is `package.json` at the repo root, and git tracks no root `package.json`.

No security exception inside 72h is needed: every fix version is older than 72h.

## A. Non-FE ledger

A candidate is the newest stable release older than 72h. "Moving" = a major tag whose target can change.

| # | Source | Current resolution | Candidate (published, age h) | Runtime now → candidate | Advisory | Disposition |
|---|---|---|---|---|---|---|
| 1 | ci.yml:66,116,167 · release.yml:61,138 · coverage.yml:51 `actions/checkout@v5` | moving → v5.1.0 `fbc6f399…` | v7.0.1 `3d3c42e5…` (2026-07-20T15:10:05Z, 1265) | node24 → node24 | none (GHSA api, 0 hits) | BEHIND-MAJOR → propose v7.0.1 SHA pin |
| 2 | ci:74,124 · rel:64,141 · cov:68 `dtolnay/rust-toolchain@stable` | branch → `6bed0761…` ("toolchain: stable", 2026-09-03T15:22:44Z, 185) | same commit | composite, no nested `uses:` | none | CURRENT → propose SHA pin |
| 2a | input `components: rustfmt, clippy` (ci:76); input `targets` (rel:66,143) | no pinned value | n/a | — | — | inputs carry no version; toolchain is row R |
| 3 | ci:79,127 · rel:69,146 · cov:71 `Swatinem/rust-cache@v2` | moving → v2.9.2 `6323deb1…` | v2.9.2 (2026-08-06T06:26:27Z, 866) | node24 | none | CURRENT → propose SHA pin |
| 4 | ci:133 · rel:72 · cov:77 `taiki-e/install-action@v2` | moving → **v2.87.10** `fa239534…` (2026-09-10T15:45:42Z, **16.6h**; v2.87.9 is 45.0h) | **v2.87.8** `d438492c…` (2026-09-07T20:15:15Z, 84.2) | composite | none | **72h VIOLATION via the moving tag** → pin SHA v2.87.8 |
| 5 | ci:173 `pnpm/action-setup@v4` with `package_json_file: app/package.json` | moving → **v4.3.0** `b906affc…` (node20). v4.4.0 `fc06bc12…` exists; its notes say "Updated the action to use Node.js 24." | v6.1.0 `ea17c68d…` (2026-09-05T07:31:28Z, 144.9). The moving `v6` tag lags at v6.0.10 `0977fd99…`. | node20 → node24 | none | BEHIND-MAJOR → pin SHA v6.1.0 |
| 5b | rel:149 `pnpm/action-setup@v4` with no inputs | same as row 5 | same as row 5 | — | — | same as row 5, plus the broken-default issue (item 6 above; evidence in section F) |
| 6 | ci:178 `actions/setup-node@v4` | moving → v4.4.0 `49933ea5…` (node20) | v7.0.0 `82076278…` (2026-07-14T02:46:05Z, 1421.6) | node20 → node24 | none | BEHIND-MAJOR. The v5.0.0 notes say: "introduces automatic caching when a valid `packageManager` field is present". |
| 7 | rel:84 · cov:100 `actions/upload-artifact@v4` | moving → v4.6.2 `ea165f8d…` (node20) | v7.0.1 `043fb46d…` (2026-04-10T17:31:14Z, 3686.9) | node20 → node24 | none | BEHIND-MAJOR. The v6 notes say: "requires a minimum Actions Runner version of 2.327.1". |
| 8 | rel:101 `actions/download-artifact@v4` | moving → v4.3.0 `d3f86a10…` (node20) | v8.0.1 `3e5f45b2…` (2026-03-11T15:44:25Z, 4408.7) | node20 → node24 | GHSA-cxww-7g56-2vh6 affects ">= 4.0.0, < 4.1.3" (fix 4.1.3), so v4.3.0 is not affected | BEHIND-MAJOR. The v8 notes say: "Hash mismatches will now error by default". |
| 9 | rel:108 `softprops/action-gh-release@v2` | moving → v2.6.2 `3bb12739…` (node20) | v3.0.3 `efb35369…` (2026-08-30T00:30:08Z, 295.9) | node20 → node24 | none | BEHIND-MAJOR. The v3 notes say: "moves the action runtime from Node 20 to Node 24". |
| 10 | rel:176 `tauri-apps/tauri-action@v0` | moving → action-v0.6.2 `84b9d35b…` (node24) | action-v1.0.0 `1deb371b…` (2026-06-29T17:04:18Z, 1767.3) | node24 | none | BEHIND-MAJOR. **Fork** below: the v1 notes say "The action will now fail if `draft: true` is set but the relevant release is not a draft". |
| R | rust-toolchain.toml:2 `channel = "stable"`, plus dtolnay@stable | 1.98.1. Stable manifest: `date = "2026-09-03"`, `version = "1.98.1 (48a229cea 2026-09-01)"`, Last-Modified "Thu, 03 Sep 2026 13:11:24 GMT" | 1.98.1 (187.2) | — | Blog post "Rust 1.98.1 fixes a" [miscompilation]; 0 CVE matches on the page | CURRENT. Floating channel → propose pinning `1.98.1` |
| N1 | ci:180 `node-version: 24.20.0` | 24.20.0 (dist Last-Modified 2026-08-26T14:24:44Z, 378.0; LTS Krypton; security=false) | 24.20.0. **24.21.0 is INELIGIBLE**: `index.json` says date 2026-09-07, but its dist files are "08 Sept 2026, 21:48" and the GitHub release is 2026-09-08T21:51:09Z, so it is 58.6h old; eligible from 2026-09-11T21:48Z | action runtime is separate from this app Node | latest Node security release is "July 29, 2026"; 24.20.0 comes after it | CURRENT. Trigger: recompute after 2026-09-11T21:48Z |
| N2 | rel:154 `node-version: 22` | floating major → 22.23.2 (Last-Modified 2026-07-29T13:54:58Z, 1050.5; security=true) | 24.20.0 exact to align with N1, or 22.23.2 exact | — | — | FLOATING → **fork** below |
| N3 | app/package.json:9 `engines.node ">=22"` | range, not a pin | — | — | — | informational |
| P | app/package.json:7 `pnpm@11.9.0+sha512.bd682d5d…` | 11.9.0 (2026-06-23T15:43:46Z). Registry integrity hex `bd682d5d…36f03b` matches the pin byte for byte. | **12.3.4** (2026-09-04T14:20:10Z, 162.1, dist-tag latest) or 11.26.0 (2026-09-06T23:52:47Z, 104.6). 12.4.0 is 69.0h (eligible 2026-09-11T11:26:56Z); 12.4.1 is 15.4h. | — | **GHSA-c59q-g84q-2gj5 (CVE-2026-82392), GHSA-vq4v-j7r6-jq4m (CVE-2026-82393), GHSA-vx52-2968-3vc6: HIGH, ">= 11.0.0, < 11.11.0", fix=11.11.0** (published 2026-07-09T20:41:43Z) | **SECURITY** → at least 11.11.0. **Fork** below: 12.x major vs 11.26.0. |
| T1 | ci:135 · cov:79 `tool: cargo-nextest` | install-action v2 manifest `{"version":"0.9.143"}`; crates.io 0.9.143 (2026-08-04T22:27:47Z, 897.9) | 0.9.143. 0.9.144 is 11.3h, ineligible | — | RustSec `crates/cargo-nextest` 404 (tokio control lists 5 advisories) | CURRENT, but resolution floats → pin `tool: cargo-nextest@0.9.143` |
| T2 | cov:79 `cargo-llvm-cov` | manifest 0.9.1 (2026-09-06T16:20:49Z, 112.1), yanked=false | 0.9.1 | — | 404 | CURRENT → pin version |
| T3 | rel:74 `cargo-dist` | no install-action manifest (404), so it falls back to cargo-binstall and crates.io latest | 0.32.0 (2026-05-22T05:58:59Z), yanked=false | — | 404 | CURRENT → pin version |
| T4 | implicit fallback `cargo-binstall` | manifest `{"version":"1.23.0"}` (2026-09-05T16:59:01Z, 135.4) | 1.23.0; license GPL-3.0-only (CI tool, not shipped) | — | 404 | CURRENT |
| I1 | `runs-on: ubuntu-latest / macos-latest / windows-latest` | README: `ubuntu-latest` → Ubuntu 24.04; `macos-latest` → macOS 26 Arm64; `windows-latest` → windows-2025-vs2026 | images rotate weekly (e.g. win25/20260907.255, 2026-09-08T11:19:27Z) | — | — | **UNKNOWN / outside the 72h rule's reach.** Propose explicit OS labels. Fork. |
| I2 | rel:162-166 apt `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf` | resolved by apt at run time | not retrieved | — | not queried | **UNKNOWN — could not retrieve.** No Ubuntu archive query was made. Blocks any candidate. |

**Reference-only workflows** (`app/.github/workflows/*`: not loaded by root Actions, per HYLLA §9). Resolved for completeness:
- `checkout@v7` → 3d3c42e5 (node24)
- `pnpm/action-setup@v6` → v6.0.10 0977fd99 (node24)
- `setup-node@v6`: not resolved to a SHA. v7.0.0 is the candidate; the v6 moving tag is newer than v6.4.0/v6.5.0.
- `upload-artifact@v7` → 043fb46d (node24)
- `tauri-action@v1` → 1deb371b (node24)
- `peter-evans/create-pull-request@v8` → 5f6978fa = v8.1.1 (2026-04-10T16:27:57Z, node24)
- `signpath/github-action-submit-signing-request@v2` → c92b9587 (release 2025-10-23T10:09:52Z, node24)
- `swatinem/rust-cache@v2`, `dtolnay@stable`, `install-action@v2` with tools `cargo-nextest,cargo-machete` and `cargo-llvm-cov,cargo-nextest`. cargo-machete: manifest 0.9.2, crates.io 0.9.2 (2026-04-15T16:52:18Z), RustSec 404.

Disposition: none needed; not on any live CI path.

**Developer's machine (surface only, nothing changed):**
- `node` is v26.8.2 (/opt/homebrew/bin; GitHub release 2026-09-09T16:07:48Z, 40.3h old, not LTS). CI uses 24.20.0, so this is drift and younger than 72h.
- The global `pnpm --version` auto-downloaded and reported 12.3.4.
- `rustc` 1.98.1 from ~/.cargo/bin. `which -a rustc` returns only that one entry, so the HYLLA §11 Homebrew-rustc shadow did not reproduce today.
- cargo-nextest 0.9.143 and cargo-llvm-cov 0.9.1 match CI.

## B. FE population

- `packages:` keys: **1216** package@version rows.
- `snapshots:` keys: 1218; the peer variants collapse onto those 1216.
- Unique names: 1070. Importer direct dependencies: 109 (82 runtime + 27 dev).
- Dependency edges parsed: 2663. Parent registry docs fetched: 560, with 0 errors, 0 unparsed ranges and 0 unknown ranges.
- Platform/optional entries (154 `cpu:` lines) are included as rows, e.g. `@tauri-apps/cli-darwin-arm64@2.11.2` at lock line 2874.
- Registry: `https://registry.npmjs.org/<name>` (full `time`, `dist-tags`, `deprecated`). Constraint ranges come from abbreviated install metadata (dependencies + optional + peer).
- Advisories: `POST https://registry.npmjs.org/-/npm/v1/security/advisories/bulk`, queried 2026-09-11T08:22:31Z over 1071 names / 1777 versions. Positive control `lodash@4.17.15` → 6 GHSAs, both alone and inside the batch.

Disposition counts (all 1216 rows):

| Disposition | Rows |
|---|---|
| CURRENT | 555 |
| PARENT-BLOCKED | 465 |
| REFRESHABLE-UNDER-PARENTS | 106 |
| BUMP-WITHIN-SPEC | 55 |
| SECURITY-REFRESHABLE-UNDER-PARENTS | 14 |
| SPEC-BLOCKED | 12 |
| OVERRIDE-PINNED | 3 |
| SECURITY-PARENT-BLOCKED | 2 |
| PRERELEASE-NO-STABLE-LINE | 2 |
| NO-ELIGIBLE-STABLE | 1 |
| SECURITY-BUMP-WITHIN-SPEC | 1 |

Deprecated current versions: 1 (`node-domexception`). Unknown fetches: 0.

**Full per-row ledger** (1216 rows, 20 columns): lock line, name, resolved, published, direct flag, every parent range, candidate under constraints, newest eligible stable, newer-but-under-72h, deprecated flag, advisories with ranges, minimum security fix, disposition, blocked_by, hold/trigger, registry URL.
`/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pf_r_ledger.tsv` (444974 bytes, sha256 `ba7fdc740af908ee9b4b83ae457acc143190266c5f4e72647a3b1773b1b7221b`).
To replay: `python3 -B` on `pf_r_npm.py`, then `pf_r_adv.py`, `pf_r_ledger.py`, `pf_r_parents_run.py`, `pf_r_render_run.py` (same scratchpad dir).

Standing hold text per disposition (it is in the TSV):
- **PARENT-BLOCKED:** "newer eligible excluded by parent range(s) in blocked_by; trigger = bump of the named parent(s)".
- **SPEC-BLOCKED:** a major outside the specifier, or a co-resolved exact sibling pin; trigger = PF-I major decision, re-evaluate 2026-10-11.
- **OVERRIDE-PINNED:** `app/pnpm-workspace.yaml:8-11` override; trigger = react-scan upgrade.

## C. Direct FE rows not CURRENT

Format: name resolved → candidate (age h) | newest eligible (age h) | newer but under 72h. The other 41 direct rows are CURRENT.

**BUMP-WITHIN-SPEC:**
- @ai-sdk/anthropic 3.0.94→3.0.116 (221.1) | 4.0.49 | 3.0.117, 4.0.50-52
- @ai-sdk/cerebras 2.0.57→2.0.80 (287.5) | 3.0.44
- @ai-sdk/google 3.0.83→3.0.121 (182.9) | 4.0.64
- @ai-sdk/groq 3.0.42→3.0.64 (287.4) | 4.0.37
- @ai-sdk/openai 3.0.81→3.0.109 (134.0) | 4.0.60
- @ai-sdk/react 3.0.209→3.0.280 (154.7) | 4.0.96
- @ai-sdk/xai 3.0.103→3.0.130 (287.4) | 4.0.54
- @biomejs/biome 2.5.0→2.5.12 (192.9) | 2.5.13 under 72h
- @codemirror/commands 6.10.4→6.11.0 · lang-html 6.4.11→6.4.12 · lang-markdown 6.5.0→6.5.2 · legacy-modes 6.5.3→6.5.4 · search 6.7.1→6.7.2 · state 6.7.0→6.7.4 (160.7) · view 6.43.4→6.43.11 (187.4)
- @fontsource-variable/inter and @fontsource/jetbrains-mono 5.2.8→5.3.0
- @hugeicons/core-free-icons 4.2.2→4.3.2 (92.3) · @hugeicons/react 1.1.9→1.1.10
- @playwright/test 1.61.1→1.63.0 (153.6)
- @replit/codemirror-vim 6.3.0→6.4.0
- @rolldown/plugin-babel 0.2.3→0.2.4 (99.7)
- @tailwindcss/vite 4.3.1→4.3.3
- @tanstack/react-virtual 3.14.5→3.14.11 (90.0)
- @tauri-apps/cli 2.11.2→2.11.4 · plugin-clipboard-manager 2.3.2→2.3.3 · plugin-notification 2.3.3→2.4.0 · plugin-opener 2.5.4→2.5.5 · plugin-store 2.4.3→2.4.4
- @types/node 25.9.3→25.9.5 | 26.5.0 | 25.9.6, 26.5.1 under 72h
- @types/react 19.2.17→19.2.18 · @types/react-dom 19.2.3→19.2.7 | 19.3.0 under 72h
- @uiw/* theme packages (8) and @uiw/react-codemirror 4.25.10→4.25.11
- @vitejs/plugin-react 6.0.2→6.1.1
- codemirror-languageserver 1.22.0→1.22.1
- knip 6.17.1→6.34.0 | 6.35.x under 72h
- radix-ui 1.6.1→1.6.7
- react and react-dom 19.2.7→19.2.8 | 19.3.0 under 72h (39.0h)
- react-resizable-panels 4.12.0→4.12.4
- rollup-plugin-visualizer 7.0.1→7.1.1
- shadcn 4.11.0→4.21.0
- sonner 2.0.7→2.0.8
- streamdown 2.5.0→2.6.0
- vite 8.0.16→8.2.2 | 8.3.0 under 72h
- zod 4.4.3→4.5.4 | 4.6.0-4.6.2 under 72h
- zustand 5.0.14→5.0.15

**SECURITY-BUMP-WITHIN-SPEC:** vitest 4.1.9→4.1.11 (2026-08-18T14:27:07Z, 569.9) for GHSA-82fw-gwwq-j7x9 (CVE-2026-84373) ">= 2.1.0, < 4.1.11", fix 4.1.11. 5.0.0 is the major candidate.

**SPEC-BLOCKED (with the actual constraint):**
- @ai-sdk/openai-compatible 2.0.51: exact pin from @ai-sdk/cerebras@2.0.57; clears when cerebras is bumped.
- ai 6.0.207: exact pin from @ai-sdk/react@3.0.209; clears when that is bumped.
- @radix-ui/react-use-controllable-state 1.2.3: exact pins from radix subpackages; clears with radix-ui 1.6.7.
- @uiw/codemirror-themes 4.25.10: exact pins from theme packages; clears with 4.25.11.
- tailwindcss 4.3.1: exact pins from @tailwindcss/node and vite 4.3.1; clears with 4.3.3.
- size-limit / @size-limit/file 12.1.0 → 13.0.3 (major).
- @babel/core 7.29.7 → 8.0.1 (major).
- typescript ~6.0.3 → 7.0.2 (major).
- vite-plugin-inspect 11.4.1 → 12.0.2 (major).
- @tauri-apps/plugin-log ~2.8.0 → 2.9.1: the tilde specifier blocks it. Propose moving it in lockstep with the Rust crate (`tauri-plugin-log = "2"`, app/src-tauri/Cargo.toml:38).
- @cosmos.gl/graph 3.3.0 → 3.4.1 (688.7): exact pin. **Fork** below.

## D. Transitive security and special rows

All fixes are older than 72h.

| Package | Current | Advisory (range) | Minimum fix (published) | Candidate under parents | Action |
|---|---|---|---|---|---|
| @ai-sdk/provider-utils | 4.0.30 | GHSA-866g-f22w-33x8 low (>=4.0.0-beta.10 <4.0.33) | 4.0.33 (2026-06-27) | blocked by exact pins in cerebras/gateway/google/groq | The in-spec @ai-sdk bumps depend on `"@ai-sdk/provider-utils":"4.0.50"`, verified for 8 packages and `ai@6.0.277` |
| @vitest/mocker | 4.1.9 | GHSA-82fw-gwwq-j7x9 | 4.1.11 | exact pin from vitest | follows the vitest bump |
| @hono/node-server | 1.19.14 | GHSA-frvp-7c67-39w9 (<1.19.15) | 1.19.15 | 1.19.17 | refresh |
| baseline-browser-mapping | 2.10.35 | GHSA-w5vr-8v7q-w6rv | 2.11.0 | 2.11.21 | refresh |
| body-parser | 2.2.2 | GHSA-v422-hmwv-36x6 | 2.3.0 | 2.3.0 | refresh |
| brace-expansion | 5.0.7 | GHSA-mh99-v99m-4gvg, GHSA-rgw5-rvv9-x895 (high) | 5.0.9 | 5.0.9 | refresh |
| browserslist | 4.28.2 | GHSA-c83g-rgw3-j3cx, GHSA-73wf-gq98-2v4g (high, <=4.28.6) | 4.28.7 | 4.28.9 | refresh |
| fast-uri | 3.1.2 | 6 high (<3.1.6) | 3.1.6 | 3.1.7 | refresh |
| ip-address | 10.2.0 | 3 (<=10.3.0) | 10.3.1 | 10.7.0 | refresh |
| js-yaml | 4.2.0 | 3 high (<4.3.2) | 4.3.2 | 4.3.2 | refresh |
| hono | 4.12.25 | 10 (<4.13.5) | 4.13.5 | 4.13.7 | refresh |
| nanoid | 3.3.12 | 2 high (<3.3.18) | 3.3.18 | 3.3.18 | refresh |
| postcss-selector-parser | 7.1.2 | GHSA-w9m9-85wc-3x92 | 7.1.3 | 7.1.6 | refresh |
| postcss | 8.5.15 | 2 (<=8.5.22) | 8.5.23 | 8.5.28 | refresh |
| qs | 6.15.2 | 2 | 6.16.0 | 6.16.0 | refresh |
| smol-toml | 1.6.1 | GHSA-7w5x-hrqm-74c2 high (<=1.7.0) | 1.7.1 | 1.8.0 | refresh |

**Special rows:**
- **PRERELEASE-NO-STABLE-LINE:** `@polka/url 1.0.0-next.29` (sirv `^1.0.0-next.24`) and `gensync 1.0.0-beta.2` (@babel/core `^1.0.0-beta.2`). Upstream has no stable release in those lines.
- **NO-ELIGIBLE-STABLE:** `node-domexception 1.0.0`, deprecated: "Use your platform's native DOMException instead". Parent: fetch-blob `^1.0.0`.
- **OVERRIDE-PINNED:** react-grab 0.1.48, react-doctor 0.8.1, deslop-js 0.8.1. I did not re-verify the pnpm-workspace comment's claims about unpublished versions: **UNVERIFIED**.

## E. Forks for the orchestrator

1. **pnpm major.** 12.3.4 is `latest`, eligible, and not affected by the advisories. 11.26.0 stays on the same major and is also safe. Compatibility with 12 is **UNKNOWN** (engines `{"node":">=18.*"}`). Policy points to 12.x; taking 11.x needs a WHY and a DL entry.
2. **release.yml Node.** Pin `22` exactly to 22.23.2, or align with ci.yml's 24.20.0.
3. **@cosmos.gl/graph 3.4.1.** The version is named in HYLLA §9 and DL-95/96; MVP_DECISIONS_LOG.md:2299 ties perf evidence to "the exact installed Cosmos 3.3.0 distribution hash". A bump needs a ruling plus a new perf capture.
4. **@types/node major.** It is ^25 while CI runs Node 24; 26.5.0 is the newest eligible.
5. **tauri-action v1.** Its draft-release breaking change interacts with softprops, which also creates the draft (release.yml:108-113 and 175-185).
6. **Runner labels and apt packages.** These are platform-managed and cannot be 72h-gated. Pinned OS labels would at least stop the label moving.
7. **SHA-pinning.** Every moving tag shown above evades the 72h rule (row 4 violates it today). Propose full-SHA pins with a version comment.

Any hold PF-I adopts needs a WHY at the pin plus a dated MVP_DECISIONS_LOG entry (DL-305). lagom and bage are excluded (DL-307) and were not inventoried.

## F. Process notes

- **The brief contradicts itself on evidence storage.** The validation plan says "Save … through absolute-path node.py comment", while the dispatch forbids node.py and repo writes. I did not run node.py; the evidence is this text plus the scratchpad artifacts.
- **Graphify calls: 1.**
- **Denied attempts:**
  - `gh auth status` (gate: not a read-only spelling).
  - A `>` redirect into the scratchpad (gate: shell write). I switched to stdout only.
  - Two `curl | rg` commands whose regex braces tripped the gate. The first of these carried the user's email in a User-Agent header; it was **denied, so nothing was sent**, and I reran it with a generic UA.
- **Side effect:** `pnpm --version`, run from repo root, downloaded the pnpm 12.3.4 binary into the user cache, outside the repo.
- **No instruction preferring shell I/O arrived this session.** Scratch scripts were written with Write and run as `python3 -B <file>`; no repo file was touched. Two small runner scripts re-exec'd my own scratch scripts with in-memory, count-asserted replacements.
- `WebFetch` (a summarizer) was used only for the Rust blog index and the Node vulnerability index; the Rust claims were re-checked by curl.

## G. Self-audit

| Claim | Backing call |
|---|---|
| Inventory and line refs | `rg 'uses:\|node-version…'`; Read ci/release/coverage/rust-toolchain/package.json/pnpm-workspace |
| HEADs and no-diff | `git rev-parse HEAD` ×2; `git diff --stat ed9b4e24 5e444357 …` |
| Release histories | `gh api --paginate repos/*/releases` (two batches) |
| Tag→SHA and runtimes | `gh api repos/R/commits/REF`; contents/action.yml (three batches) |
| install-action tool versions | manifests/*.json at v2 and v2.87.8; main.sh binstall fallback |
| crates.io tools | `crates.io/api/v1/crates/*/versions` |
| RustSec zero, with control | `gh api contents/crates/*` (tokio control = 5 files) |
| Actions GHSA zero, with control | `gh api advisories?ecosystem=actions` (tj-actions control = 2) |
| Rust 1.98.1 | channel manifest download + rg; per-version manifests; Last-Modified; blog curl; WebFetch |
| Node | `index.json` via jq; dist Last-Modified; dist listing; `gh api nodejs/node releases`; WebFetch vulnerability index |
| pnpm | `pf_r_pnpm.py` (registry, integrity hex); `pf_r_adv2.py` (bulk); `gh api advisories/GHSA-*` ×4; curl pnpm times/engines |
| FE ledger | `pf_r_npm.py`, `pf_r_adv.py` (lodash control), `pf_r_ledger.py`, `pf_r_parents_run.py`, `pf_r_render_run.py`; spot-checks of @codemirror/view and vitest by curl |
| ai-sdk fix chain | curl of 9 candidate manifests |
| release.yml pnpm default | `gh api action.yml@b906aff`; `git ls-files --error-unmatch package.json` |
| Runner labels | `gh api runner-images` README and releases |
| Local machine | `which -a`, `--version` calls |
| arrayref not in lockfiles | `rg` exit 1 over Cargo.lock and app/src-tauri/Cargo.lock |
| **UNVERIFIED** | apt package versions; the override comment's unpublished-version claims; setup-node@v6 SHA (reference-only workflow); pnpm 12 compatibility |

Full FE ledger: `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pf_r_ledger.tsv`
