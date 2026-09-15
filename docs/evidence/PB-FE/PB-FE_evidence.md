# PB-FE evidence — FE manifest / overrides / lock / Playwright browser inventory

Node PB-FE (docs/cascades/51-2026-09-14-pin-bumps). Kind research. Author lens: Opus (research role).
Verification window UTC 2026-09-14T20:54:24Z .. 2026-09-14T21:05Z. **Ages computed at 2026-09-14T21:00:00Z** (fixed NOW in scripts). Eligibility = age strictly > 72h at that instant; it moves — re-check at acquisition.
Nothing acquired, no bump, no repo edit. Scripts + raw fetched data retained under scratchpad `pbfe/` (fetch.mjs, analyze.mjs, summarize.mjs, checks.mjs, prospect.mjs, pw.mjs, pw2.mjs; npm/*.json packument slices with `fetched_utc`; rows.json; osv.json; pw/browsers-*.json).

VERDICT TOKEN: **PARTIAL** — every direct, override and all 1216 locked packages reconciled (rows appended as evidence parts 2-5); 17 locked packages carry live OSV/GHSA advisories, all fixable by eligible versions; override WHY at `app/pnpm-workspace.yaml:3-7` is REFUTED as currently worded; several genuine FORKS (majors) surfaced; Playwright browser downloads have no content-hash verification (floating-ref deviation needed); residuals listed §10.

Source labels: PRIMARY unless marked. registry.npmjs.org packuments = PRIMARY (registry itself). api.osv.dev = PRIMARY aggregator of GHSA (cross-checked against api.github.com/advisories, PRIMARY for GHSA). pnpm.io / docs.npmjs.com = PRIMARY vendor docs.

---------------------------------------------------------------------------------------------------
## 0. Inventory re-derived from bytes this session

- `app/package.json` (Read): 82 `dependencies` + 27 `devDependencies` = 109 direct (jq length); `packageManager` pnpm@11.9.0+sha512 (PB-TOOLS scope); `engines.node ">=22"`.
- `app/pnpm-workspace.yaml` (Read) lines 1-15: `minimumReleaseAge: 4320`, `minimumReleaseAgeStrict: true`, comment lines 3-7, `overrides: react-grab: 0.1.48 / react-doctor: 0.8.1 / deslop-js: 0.8.1`, `allowBuilds: esbuild: true / msgpackr-extract: false / msw: true`. **No `catalog:`/`catalogs:` key exists** (rg `catalog` over pnpm-workspace.yaml + package.json: zero hits).
- `app/pnpm-lock.yaml` (Read 1-389; parsed with yaml@2.9.0 in analyze.mjs): `lockfileVersion: '9.0'`; lock `overrides` mirror the YAML (lines 7-10); importer `.` = 109 directs (analyze stats `"directs": 109`); `packages:` = **1216** entries over **1070** unique names (fetch.mjs `names 1070 failures 0`; analyze `"packages": 1216`).
- Owned-package exemption (DL-307): `rg -c "^(lagom|bage|@hylla|hylla)"` over inventory → exit 1 (zero); positive control `rg -c "^react@"` → 1. **No lagom/bage in FE tree; no exemption applies; no other ownership claimed.**
- CI install: `.github/workflows/ci.yml:185` and `release.yml:170` `run: pnpm install --frozen-lockfile` (rg).
- Playwright projects: `app/playwright.config.ts:235,239,243` all `devices["Desktop Chrome"]` → only the chromium family is exercised.

## 1. Registry integrity / immutability (applies to every lock row)

- Lock integrity: 1216/1216 rows carry `resolution: {integrity: sha512-…}`; 0 non-sha512 (checks `nonsha512: []`); **1216/1216 equal the registry's `dist.integrity` for that exact version** (analyze `integrity_match: 1216`). 0 tarball/git/directory resolutions (rg `resolution: \{(tarball|type|directory|repo)` zero hits).
- 1216/1216 registry versions carry ≥1 `dist.signatures` entry; 435 carry `dist.attestations` (checks). Whether pnpm verifies registry signatures/attestations: **UNVERIFIED — not researched**.
- npm immutability, PRIMARY https://docs.npmjs.com/policies/unpublish (WebFetch 2026-09-14): "Once `package@version` has been used, you can never use it again. You must publish a new version even if you unpublished the old one." and "you can unpublish anytime within the first 72 hours after publishing." → a >72h version name cannot be re-pointed to new bytes (it can still be unpublished under policy conditions — residual).
- pnpm tarball check, PRIMARY https://pnpm.io/errors (WebFetch): "ERR_PNPM_TARBALL_INTEGRITY: This error indicates that the downloaded package's tarball did not match the expected integrity checksum." with remedy for npm registry "The lockfile's integrity value may be incorrect". → lock sha512 is the enforced content identity at fetch. PARTIAL: docs only, pnpm 11.9.0 source call site not read.
- https://pnpm.io/settings/store (WebFetch): `verifyStoreIntegrity` "Default: true"; `strictStorePkgContentCheck` "Default: true".
- https://pnpm.io/cli/install (WebFetch): `--frozen-lockfile` "For CI: true, if a lockfile is present"; "fails to install if the lockfile is out of sync with the manifest".
- **Conclusion (npm-registry artifacts): enforced content identity = lock sha512 (verified equal to registry for all 1216) + npm no-reuse policy. No floating-ref deviation needed for registry tarballs.** Browser artifacts are different — §5.

## 2. Direct dependencies (109 rows) — evidence part 3 (`directs.md`)

Columns: key, kind, specifier, locked, release UTC, age h, latest eligible stable (semver-max, non-prerelease, non-deprecated, age>72h) with release UTC, max eligible inside current specifier, newer versions ≤72h, deprecated, OSV at locked, OSV at latest-eligible. All 109 locked versions are >72h old (analyze `lt72: []`), none deprecated, none unpublished.

Summary:
- **Already latest eligible (41)**: every row marked `=LOCKED` in part 3 (e.g. @codemirror/autocomplete 6.20.3, @xterm/* , react-scan 0.5.7, sigma 3.0.3, graphology 0.26.0, jsdom 30.0.1, @testing-library/react 16.3.3, @tauri-apps/api 2.11.1).
- **Latest eligible is inside the current specifier (50)**: e.g. @biomejs/biome 2.5.0→2.5.13 (2026-09-10T11:09:56Z), vite 8.0.16→8.3.0 (2026-09-10T11:30:26Z), knip 6.17.1→6.35.1, shadcn 4.11.0→4.21.0, zod 4.4.3→4.6.2 (2026-09-10T21:44:31Z), react/react-dom 19.2.7→19.3.0 (2026-09-09), @playwright/test 1.61.1→1.63.0 (2026-09-04T22:44:00Z), radix-ui 1.6.1→1.6.7, @codemirror/view 6.43.4→6.43.11, @tanstack/react-virtual 3.14.5→3.14.12 (2026-09-11T15:42:21Z, crosses 72h at 2026-09-14T15:42Z — eligible by ~5h).
- **Latest eligible OUTSIDE the current specifier (18 packages; size-limit pair shares a row) — FORK for orchestrator**:
  | direct | locked | max in specifier | latest eligible (UTC) | note |
  |---|---|---|---|---|
  | @ai-sdk/anthropic ^3.0.94 | 3.0.94 | 3.0.118 | 4.0.53 (2026-09-11T18:55:38Z) | major; 4.x pins provider-utils 5.0.40 |
  | @ai-sdk/cerebras ^2.0.57 | 2.0.57 | 2.0.81 | 3.0.48 (2026-09-11T18:59:17Z) | major |
  | @ai-sdk/google ^3.0.83 | 3.0.83 | 3.0.122 | 4.0.68 (2026-09-11T18:55:35Z) | major; 4.0.69 ≤72h |
  | @ai-sdk/groq ^3.0.42 | 3.0.42 | 3.0.66 | 4.0.41 | major |
  | @ai-sdk/openai ^3.0.81 | 3.0.81 | 3.0.112 | 4.0.66 | major |
  | @ai-sdk/openai-compatible ^2.0.51 | 2.0.51 | 2.0.75 | 3.0.48 | major |
  | @ai-sdk/react ^3.0.209 | 3.0.209 | 3.0.284 | 4.0.101 | major; pulls ai 7 + NEW @ai-sdk/mcp 2.0.49 |
  | @ai-sdk/xai ^3.0.103 | 3.0.103 | 3.0.132 | 4.0.58 | major |
  | ai ^6.0.207 | 6.0.207 | 6.0.281 | 7.0.98 (2026-09-11T18:56:10Z) | major; TERAX.md: "keep the `Agent` / `DirectChatTransport` shape; the rest of the system depends on AI SDK v6 chat semantics" |
  | @babel/core ^7.29.7 | 7.29.7 | 7.29.7 | 8.0.5 (2026-09-10T21:13:19Z) | major; NEW verkit, empathic, @types/gensync |
  | @cosmos.gl/graph 3.3.0 | 3.3.0 | 3.3.0 | 3.4.1 (2026-08-13T15:37:50Z) | DL-323 item 3 already RULED bump to 3.4.1; >72h, no OSV, integrity n/a until acquired |
  | @size-limit/file ^12.1.0 + size-limit ^12.1.0 | 12.1.0 | 12.1.0 | 13.0.3 (2026-07-30) | major; peer `size-limit "13.0.3"` → must move together; 13.1.1 ≤72h |
  | @tauri-apps/plugin-log ~2.8.0 | 2.8.0 | 2.8.0 | 2.9.1 (2026-08-31T11:20:30Z) | tilde-constrained; Rust-side tauri-plugin-log pairing not checked (PB-other) |
  | @types/node ^25.9.3 | 25.9.3 | 25.9.6 | 26.5.1 (2026-09-09T18:09:34Z) | major; pairs with PB-TOOLS Node-line fork (24 LTS vs 26) |
  | typescript ~6.0.3 | 6.0.3 | 6.0.3 | 7.0.2 (2026-07-08T15:55:18Z) | major; 7.0.2 depends on 20 NEW `@typescript/typescript-<platform>` native packages |
  | vite-plugin-inspect ^11.4.1 | 11.4.1 | 11.4.1 | 12.0.2 (2026-07-13) | major; NEW @vitejs/devtools-kit |
  | vitest ^4.1.9 | 4.1.9 | **4.1.11 (2026-08-18T14:27:07Z)** | 5.0.0 (2026-09-03T12:24:30Z) | **SECURITY**: GHSA-82fw-gwwq-j7x9 fixed 4.1.11; either candidate clears it |
- Pinned-exact directs (specifier has no range): @cosmos.gl/graph 3.3.0, @react-sigma/core 5.0.6, graphology 0.26.0, graphology-layout-forceatlas2 0.10.1, sigma 3.0.3, @testing-library/dom 10.4.1, @testing-library/react 16.3.3, jsdom 30.0.1 — only cosmos has a newer eligible version (@testing-library/dom 10.4.2 is ≤72h, eligible after 2026-09-16T18:08:36Z).
- Directs with a newer version ≤72h (NOT eligible; eligible-after UTC, from packument time + 72h): @ai-sdk/google 4.0.69 → 2026-09-15T01:22:19Z; @ai-sdk/react 4.0.102 → 2026-09-15T01:22:10Z, 4.0.103 → 2026-09-17T19:53:26Z; @hugeicons/core-free-icons 4.3.3 → 2026-09-17T10:44:53Z; @size-limit/file 13.1.1 → 2026-09-15T15:08:16Z; size-limit 13.1.1 → 2026-09-15T15:08:58Z; @tanstack/react-virtual 3.14.13 → 2026-09-17T10:22:44Z; @testing-library/dom 10.4.2 → 2026-09-16T18:08:36Z; ai 7.0.99 → 2026-09-15T01:25:13Z, 7.0.100 → 2026-09-17T19:54:18Z; tailwind-merge 3.7.0 → 2026-09-15T20:10:15Z; zod 4.6.3/4.6.4/4.6.5 → 2026-09-15T22:23:48Z / 2026-09-16T00:12:11Z / 2026-09-16T23:25:14Z.
- Candidates within 12h of the 72h boundary at NOW (eligibility may differ at acquisition): all @ai-sdk/* 4.x and ai 7.0.98 (released 2026-09-11T18:55-19:03Z), @ai-sdk/provider-utils 5.0.40, @ai-sdk/provider 4.0.14, @tanstack/react-virtual 3.14.12 / virtual-core 3.17.10, @luma.gl/* 9.4.1, import-in-the-middle 3.5.1, micromark-extension-gfm-table 2.1.2, open 11.0.3, yaml 2.9.1 (checks `boundary_12h`).

## 3. Advisories — evidence part 4 (`advisories.md`, verbatim OSV summaries + event ranges + chains)

OSV querybatch over all 1216 locked name@version (analyze.mjs). **Positive control in the same run**: lodash@4.17.20 → 5 vulns, minimist@1.2.5 → 1 vuln (`"control": [5, 1]`), so zero results are real zeros. Cross-check via GitHub Advisory API (second source): `vitest@4.1.9` → `GHSA-82fw-gwwq-j7x9 medium 2026-09-08T20:46:45Z`; `@ai-sdk/provider-utils@4.0.30` → `GHSA-866g-f22w-33x8 low`; `zod@4.4.3` → 0; `playwright@1.61.1` → 0. No hit is withdrawn.

**17 locked packages with advisories (39 advisory IDs):**
| locked | advisories (severity) | fixed-in (same major) | eligible fix inside the imposing parent range? | chain to importer (first) |
|---|---|---|---|---|
| @ai-sdk/provider-utils@4.0.30 | GHSA-866g-f22w-33x8 LOW "Uncontrolled Resource Consumption" | 4.0.33 | **NO — every parent pins EXACT `"4.0.30"`** (@ai-sdk/cerebras 2.0.57, gateway 3.0.133, google 3.0.83, groq 3.0.42, openai-compatible 2.0.51, react 3.0.209, ai 6.0.207). CONSTRAINED: fix requires bumping those directs; in-specifier maxima (cerebras 2.0.81, google 3.0.122, groq 3.0.66, openai-compatible 2.0.75, react 3.0.284, ai 6.0.281) all pin provider-utils **4.0.51** (4.0.51 released 2026-09-09T18:15:44Z; OSV 0). First in-specifier versions pinning ≥4.0.33: cerebras 2.0.60, google 3.0.86, groq 3.0.45, openai-compatible 2.0.54, react 3.0.216, ai 6.0.214 | @ai-sdk/cerebras@2.0.57[direct] |
| @hono/node-server@1.19.14 | GHSA-frvp-7c67-39w9 MODERATE (Windows serve-static traversal) | 1.19.15 | yes: @modelcontextprotocol/sdk@1.29.0 `^1.19.9` → 1.19.17 (OSV 0) | shadcn→@modelcontextprotocol/sdk→ |
| @vitest/mocker@4.1.9 | GHSA-82fw-gwwq-j7x9 MODERATE | 4.1.11 | parent vitest@4.1.9 pins `"4.1.9"` → needs vitest direct bump (4.1.11 in specifier) | vitest[direct] |
| baseline-browser-mapping@2.10.35 | GHSA-w5vr-8v7q-w6rv MODERATE | 2.11.0 | yes: browserslist `^2.10.12` → 2.11.22 | @babel/core→…→browserslist→ |
| body-parser@2.2.2 | GHSA-v422-hmwv-36x6 LOW | 2.3.0 | yes: express@5.2.1 `^2.2.1` → 2.3.0 | shadcn→MCP sdk→express→ |
| brace-expansion@5.0.7 | GHSA-mh99-v99m-4gvg HIGH, GHSA-rgw5-rvv9-x895 HIGH | 5.0.9 | yes: minimatch@10.2.5 `^5.0.5` → 5.0.9 | shadcn→ts-morph→@ts-morph/common→minimatch→ ; react-scan→react-doctor→… |
| browserslist@4.28.2 | GHSA-73wf-gq98-2v4g HIGH, GHSA-c83g-rgw3-j3cx HIGH | 4.28.7 | yes: `^4.24.0`/`^4.26.2`/`>= 4.21.0` → 4.28.9 | @babel/core→helper-compilation-targets→ ; shadcn→ |
| fast-uri@3.1.2 | 6× HIGH (GHSA-4c8g-83qw-93j6, -7p8r-x3mc-p8w7, -f65p-4m7j-42xc, -fph4-wmhf-6fwf, -jqff-g426-hqxp, -v2hh-gcrm-f6hx) | 3.1.6 | yes: ajv@8.20.0 `^3.0.1` → 3.1.7 (OSV 0) | shadcn→MCP sdk→ajv→ ; react-scan→react-doctor→conf→ajv→ |
| hono@4.12.25 | 10× (MODERATE/LOW) incl. GHSA-crvj-82cr-hjcx, -g6gw-c38x-mqfc, -gqvv-2mrq-wpjv fixed 4.13.5 | 4.13.5 | yes: `^4` / `^4.11.4` → 4.13.7 | shadcn→MCP sdk→ |
| ip-address@10.2.0 | GHSA-mwp4-54f8-5fhr HIGH, -22jq-vg5j-6vgg, -4xrf-jv44-h6hh MODERATE | 10.3.1 | yes: express-rate-limit `^10.2.0` → 10.7.0 | shadcn→MCP sdk→express-rate-limit→ |
| js-yaml@4.2.0 | 3× HIGH | 4.3.2 | yes: cosmiconfig@9.0.2 `^4.1.0` → 4.3.2 | shadcn→cosmiconfig→ |
| nanoid@3.3.12 | GHSA-28wg-ghj8-5hjv HIGH, GHSA-2v37-7h3g-55p8 HIGH | 3.3.18 | yes: postcss `^3.3.12` → 3.3.19 | vite→postcss→ ; shadcn→postcss→ |
| postcss-selector-parser@7.1.2 | GHSA-w9m9-85wc-3x92 LOW | 7.1.3 | yes: shadcn `^7.1.0` → 7.1.6 | shadcn→ |
| postcss@8.5.15 | GHSA-r28c-9q8g-f849 HIGH, GHSA-fxqj-rqcc-2cmp MODERATE | 8.5.23 | yes: vite `^8.5.15`, shadcn `^8.5.6` → 8.5.28 | vite[direct]→ ; shadcn→ |
| qs@6.15.2 | GHSA-4mjr-xmp4-gh2g, GHSA-x5fp-wj9c-mxmx MODERATE | 6.16.0 | yes: `^6.14.1`/`^6.14.0` → 6.16.0 | shadcn→MCP sdk→express→ |
| smol-toml@1.6.1 | GHSA-7w5x-hrqm-74c2 HIGH | 1.7.1 | yes: knip@6.17.1 `^1.6.1` → 1.8.0 | knip[direct]→ |
| vitest@4.1.9 | GHSA-82fw-gwwq-j7x9 MODERATE | 4.1.11 | direct `^4.1.9` → 4.1.11 | direct |

Second OSV batch over the 17 in-range candidate versions and over every latest-eligible candidate: **0 hits** (analyze `osv_latest_eligible` empty for all rows; summarize in-range OSV column all `[]` except the exact-pinned provider-utils/mocker cases). OSV over 205 first-level newly-resolved packages of direct candidates (prospect.mjs): **zero hits**.

**Consequence for PB-ADOPTION (security ordering under HYLLA §2):** all 17 are >72h fixes available now; none needs a ≤72h exception, so **no `minimumReleaseAgeExclude` entry is required**. 15 of 17 clear by re-resolving inside their existing parent ranges. 2 (@ai-sdk/provider-utils, @vitest/mocker) are CONSTRAINED by EXACT parent pins (`"4.0.30"`, `"4.1.9"`); they clear only when the pinning parents move — and every such parent is a direct (or `ai`→@ai-sdk/gateway) whose CURRENT `^` specifier already admits a fixed version (in-specifier maxima of @ai-sdk/* 3.x/2.x and ai 6.0.281 pin provider-utils 4.0.51; ai 6.0.281 pins @ai-sdk/gateway 3.0.192 which pins provider-utils "4.0.51" (jq); vitest 4.1.11 pins @vitest/mocker "4.1.11" (jq)). BOUNDARY: ai 6.0.281 (2026-09-11T18:55:08Z) and gateway 3.0.192 (2026-09-11T18:55:06Z) are eligible by only ~2h at NOW. So all 17 are clearable by a lock refresh within current specifiers, with no package.json range change; cross-major moves are optional FORKS, not security requirements.

## 4. Overrides at `app/pnpm-workspace.yaml:8-11` — current WHY REFUTED as worded

Current comment (Read, lines 3-7): "react-scan@0.5.7's transitives declare dependency versions that were never published: react-grab@0.2.0 wants bippy@^0.6.1 (latest 0.6.0), and react-doctor@0.9.12 -> deslop-js wants oxc-parser@^0.143.0 (latest 0.139.0). Any re-resolution of this tree fails without these pins."

Registry now (packuments fetched 2026-09-14T20:54:55-57Z, checks.mjs + jq):
- bippy `0.6.1` published **2026-07-23T03:12:34Z**; dist-tags latest 0.7.3. `maxSatisfying(^0.6.1)` = 0.6.1. → "latest 0.6.0 / never published" **REFUTED**.
- oxc-parser `0.143.0` published **2026-08-03T13:47:35Z**; latest 0.150.0 (2026-09-14T11:41:31Z). → **REFUTED**.
- react-scan@0.5.7 dependencies (registry): `"react-doctor": "latest"`, `"react-grab": "latest"`, `"bippy": "^0.5.39"` → react-scan resolves those two by **dist-tag `latest`, a floating ref**.
- react-doctor dist-tag latest = 0.9.14 published **2026-09-12T11:40:17Z (≤72h at NOW)**; its deps include `"typescript": ">=5.0.4 <6"`, `"playwright-core": "^1.62.1"`, `"oxc-parser": "^0.148.0"`, `"oxlint": ">=1.81.0 <1.82.0"`. react-grab latest 0.2.0 (2026-08-16T09:37:09Z) deps `bippy ^0.6.1`, `@react-grab/cli 0.2.0`. deslop-js latest 0.9.12 deps `oxc-parser ^0.143.0`.
- Locked override targets: react-doctor@0.8.1 (2026-07-18T06:40:48Z), deslop-js@0.8.1 (2026-07-18T06:40:48Z; deps `oxc-parser ^0.138.0`), react-grab@0.1.48 (2026-07-04T05:57:49Z; deps `bippy ^0.5.43`). All sha512 match, OSV 0.
- react-scan: dist-tag latest 0.5.7 (= locked). 1.2.0 exists but `deprecated: "bad release, use 0.5.0"` (jq) → correctly excluded; no eligible newer react-scan.
- INFERENCE (not executed — resolution is out of scope for a researcher): the overrides are still load-bearing, but for a different reason — without them `react-doctor: latest` would currently resolve 0.9.14, which `minimumReleaseAgeStrict: true` rejects until 2026-09-15T11:40:17Z, and `latest` is non-reproducible by construction. Whether an unpinned resolution would actually fail today is **UNVERIFIED** (would need a pnpm resolution run = acquisition).

Proposed corrected WHY (text for the orchestrator to place at the controlling YAML declaration; NOT applied):
```yaml
# react-scan@0.5.7 (latest non-deprecated react-scan) declares react-doctor and
# react-grab as dist-tag "latest", a floating ref that changes on every upstream
# publish and can name a version younger than minimumReleaseAge. These overrides
# pin the transitive tree to the reviewed versions. Remove when react-scan
# publishes a release with versioned ranges, or when react-scan is dropped.
overrides:
  react-grab: 0.1.48
  react-doctor: 0.8.1
  deslop-js: 0.8.1
```
Latest eligible override alternatives at NOW: react-grab 0.2.0 (2026-08-16), react-doctor 0.9.13 (2026-09-02T04:39:08Z), deslop-js 0.9.12 (2026-08-13). Choosing them is a FORK (react-doctor ≥0.9.x brings a separate TypeScript <6 and playwright-core ^1.62.1 into a devDependency subtree). Dated decisions-log entry owed per acceptance clause 3 (DL-305 path) — orchestrator's to write.

## 5. Playwright-selected browser artifacts

- @playwright/test@1.61.1 → playwright@1.61.1 → playwright-core@1.61.1 (lock rows; releases 2026-06-23T19:49:12Z / 19:49:00Z / 19:49:07Z).
- playwright-core-1.61.1.tgz downloaded from `https://registry.npmjs.org/playwright-core/-/playwright-core-1.61.1.tgz`; computed `sha512-h7Qlt6m4…Lkg==` — **registry-match true, lock-match true** (pw.mjs). `package/browsers.json` (verbatim, installByDefault entries): chromium rev "1228" browserVersion "149.0.7827.55" "Chrome for Testing"; chromium-headless-shell rev "1228" "149.0.7827.55"; firefox rev "1532" "151.0"; webkit rev "2311" "26.5" (revisionOverrides mac14 "2251", debian11 "2105", ubuntu20.04 "2092"); ffmpeg rev "1011" (mac12 "1010"). Not default: chromium-tip-of-tree 1432 "151.0.7886.0", firefox-beta 1526 "152.0b1", winldd 1007, android 1001.
- Candidate playwright-core-1.63.0.tgz (published 2026-09-04T22:43:09Z): computed `sha512-rYCsBF/M…mCg==` registry-match true. browsers.json: chromium/headless-shell rev "1243" "153.0.8010.12"; firefox "1543" "155.0"; webkit "2359" "26.6" (mac14 "2251"); ffmpeg "1011".
- Download provenance (1.61.1 `package/lib/coreBundle.js`, read): `PLAYWRIGHT_CDN_MIRRORS = ["https://cdn.playwright.dev/dbazure/download/playwright", "https://playwright.download.prss.microsoft.com/dbazure/download/playwright", "https://cdn.playwright.dev"]` (l.28153-28158); CfT builds `path: \`builds/cft/${browserVersion}/${suffix}\`` mirror `https://cdn.playwright.dev` (l.28017-28022); override `getFromENV("PLAYWRIGHT_DOWNLOAD_HOST")` (l.29204).
- Integrity of browser download (1.61.1 `downloadFile`, l.27899-27941, read): the only check is `if (!chunked && downloadedBytes !== totalBytes)` → "Download failed: size mismatch". No hash comparison in `downloadBrowserWithProgressBar`/`downloadFile`. Keyword scan `sha256|sha512|checksum|createHash` over the bundle: hits only in certificate/WebAuthn/cwd-token code (l.7360-7420, 12275-12325, 71601); positive control `rg -c createHash` = 9. Same pattern in 1.63.0 (l.32565 size mismatch; no download-path hash). **Status: SUSPECTED absence of content-hash verification** (static read of both versions; §12 absence bar — accept-vs-control probe + second lens — not met).
- Artifact dates (HEAD over redirects, curl -sSIL, mac15-arm64 path only):
  - chromium 149.0.7827.55 `chrome-mac-arm64.zip` → 307 to `storage.googleapis.com/chrome-for-testing-public/…`, `last-modified: Fri, 29 May 2026 03:12:47 GMT`, `x-goog-hash: md5=buJBBrGIX2ireeELGVumkA==`, length 179277110; headless-shell `Fri, 29 May 2026 03:12:54 GMT` length 98043456.
  - firefox 1532 `Thu, 11 Jun 2026 23:40:26 GMT` len 103615809; webkit 2311 mac-15-arm64 `Thu, 11 Jun 2026 00:13:03 GMT` len 80910090; ffmpeg 1011 `Thu, 19 Dec 2024 00:07:27 GMT` len 1097141 (served by playwright.download.prss.microsoft.com).
  - candidate: chromium 153.0.8010.12 `Tue, 25 Aug 2026 23:06:53 GMT`; headless-shell `23:07:02 GMT`; firefox 1543 `Wed, 02 Sep 2026 21:01:47 GMT`; webkit 2359 `Tue, 01 Sep 2026 19:24:46 GMT`. All >72h at NOW.
- **Immutability of CDN artifacts: no primary-documented immutable-publication guarantee found; not searched beyond the code read → floating-ref deviation required.** Proposed PB floating-ref WHY (for decisions log + beside `@playwright/test` pin/catalog entry):
  > Playwright browsers are fetched by revision/version path from cdn.playwright.dev (Chrome-for-Testing GCS bucket / Microsoft ESRP CDN) and verified only by Content-Length, not by hash. The browser identity is fixed by the locked playwright-core sha512 (browsers.json), but the bytes behind each URL are not content-pinned. Accepted for the local e2e tier only (hosted CI does not run `pnpm test:e2e`, HYLLA §2.1). Re-evaluate when Playwright ships download checksums, when e2e enters hosted CI, or on any Playwright bump.

## 6. Transitive inventory — evidence part 2 (`inventory.tsv`, 1216 rows)

Columns: key · release_utc · age_h · lock sha512==registry · deprecated · latest eligible stable@release · is-latest-eligible · max eligible inside the parent-declared ranges (or importer specifier) · OSV locked · OSV latest-eligible · parents with their declared range (first 4, "+N" count). Parent ranges come from the parent version's registry manifest `dependencies`/`optionalDependencies`/`peerDependencies`; 0 rows lack a parent or importer (`noParent: []`); 0 unresolved parent ranges (`qmark: []`).
- 545/1216 already the package's latest eligible stable; 671 not; **199 locked transitives are behind the max eligible version their own parents already allow** (a within-range lock refresh would move them).
- 1 deprecated: `node-domexception@1.0.0` "Use your platform's native DOMException instead" ← `fetch-blob@3.2.0 ^1.0.0` (no non-deprecated node-domexception exists: latest-eligible `null`). CONSTRAINED; re-evaluation trigger: fetch-blob/node-fetch parent bump.
- Floating-ref ranges in the tree: `react-doctor@0.8.1` and `react-grab@0.1.48` ← `react-scan@0.5.7 "latest"` (§4). `*` ranges exist (e.g. @types/d3-*, jiti, jsdom as peers) — wildcard semver, bounded by lock.
- Dist-tag anomalies (semver-max > maintainer `latest` tag; my "latest eligible" column would over-state these): accepts latest 1.3.8 / next 2.0.0; fresh latest 0.5.2 / next 2.0.0; @iarna/toml latest 2.2.5 / toml-1.0.0-rc.1 3.0.0; get-intrinsic latest 1.3.0 / untagged 1.3.1. For these four the eligible comparison should use the `latest` tag.
- Licences (registry `license` field over the 1216 versions): MIT 995, ISC 71, Apache-2.0 56, MIT OR Apache-2.0 18, BSD-3-Clause 18, Apache-2.0 OR MIT 13, BSD-2-Clause 13, **MPL-2.0 12** (permitted DL-308), SEE LICENSE IN LICENSE 3, BlueOak-1.0.0 3, MIT-0 2, OFL-1.1 2, undefined 2, Python-2.0 1, CC-BY-4.0 1, (MPL-2.0 OR Apache-2.0) 1, (AFL-2.1 OR BSD-3-Clause) 1, CC0-1.0 1, Unlicense 1, 0BSD 1, (MIT OR CC0-1.0) 1. **No GPL/AGPL string.** "SEE LICENSE IN LICENSE" ×3 and undefined ×2 not resolved — residual.

## 7. Prospective reachability for each direct candidate — evidence part 5 (`prospect.md`)

For each non-latest direct: the latest-eligible candidate and (if different) the max-in-specifier candidate; for every dependency whose declared range is NOT satisfied by an already-locked version, the parent→range and the max eligible version (release UTC); peer ranges vs lock. First level only — **never universal transitive-latest**; second-level resolution is PB-ADOPTION's frozen-lock reconciliation.
- NEW package names introduced (not in lock at any version): @ai-sdk/mcp 2.0.49 (via @ai-sdk/react 4.0.101 `"2.0.49"`, 2026-09-11T18:57:09Z — boundary); verkit 0.3.2, empathic 2.0.1, @types/gensync 1.0.5 (via @babel/core 8.0.5); @replit/codemirror-vim-core 0.1.0 (via @replit/codemirror-vim 6.4.0 `^0.1.0`, 2026-07-28T23:48:53Z); cn 0.2.6 (2026-09-06T12:13:35Z) and socks 2.8.10 (via shadcn 4.21.0); 20× @typescript/typescript-<platform> 7.0.2 (via typescript 7.0.2); @vitejs/devtools-kit 0.4.12 (via vite-plugin-inspect 12.0.2).
- Move-together couplings (peer ranges): react-dom 19.3.0 peer `react "^19.3.0"`; @types/react-dom 19.3.0 peer `@types/react "^19.3.0"`; @size-limit/file 13.0.3 peer `size-limit "13.0.3"`; vite 8.3.0 needs `rolldown "~1.2.6"` (lock 1.0.3) and `postcss "^8.5.28"`; shadcn 4.21.0 needs `undici "^7.27.2"` while lock holds 8.10.0 (a second undici line); @vitejs/plugin-react 6.1.1 optional-looking peer `oxc-transform-react "^0.145.0"` not locked.
- "UNSATISFIED-by-lock" peers in part 5 were not checked against `peerDependenciesMeta.optional` — residual; most (sass, less, terser, @vitest/ui…) are conventionally optional.
- OSV over the 205 newly-resolved first-level candidate versions: **zero hits**.

## 8. Orchestrator acquisition checklist (evidence needed BEFORE each acquisition)

For every package/version acquired (direct bump, in-range refresh, or newly reachable):
1. Re-fetch packument; `time[version]` + 72h < acquisition UTC; version present in `versions` (not unpublished); `deprecated` absent.
2. OSV querybatch at that exact version with the lodash@4.17.20 / minimist@1.2.5 control in the same batch.
3. Post-resolution frozen lock: every new `resolution.integrity` equals registry `dist.integrity` (script: analyze.mjs logic); no tarball/git resolutions.
4. For newly reachable names (§7 list + whatever second-level resolution adds): same 1-3, done by PB-ADOPTION over the actual frozen lock.
5. Playwright bump: extract browsers.json from the acquired playwright-core tarball; HEAD each installByDefault artifact for the platforms actually used (mac arm64 local; linux x64 if e2e runs in CI); record last-modified >72h.
6. Global guard: keep `minimumReleaseAge: 4320` + `minimumReleaseAgeStrict: true`; **no `minimumReleaseAgeExclude` is required by this inventory** (every advisory fix has an eligible version). Inherited PB-TOOLS semantics (PB-TOOLS evidence §4d, quoted there from pnpm docs): exact form `- nx@21.6.5` / `- webpack@4.47.0 || 5.102.1`; bare name "applies to all versions of that package" — so any future exception must use `name@version`, never a bare name.
7. Catalog: DL-323 item 1 requires held-back pins in a pnpm catalog. Syntax (https://pnpm.io/catalogs, WebFetch): YAML `catalog:` map and package.json `"react": "catalog:"`. Proposed shape for any direct held below latest eligible (e.g. if the orchestrator holds `ai`/`@ai-sdk/*` on v6-line, `typescript` on 6.x, `@babel/core` on 7.x, `vitest` on 4.1.11, `size-limit` on 12.x):
   ```yaml
   catalog:
     # WHY: <concrete incompatibility>; latest eligible <ver> (<UTC>); re-evaluate when <trigger>
     typescript: ~6.0.3
   ```
   with `app/package.json` `"typescript": "catalog:"`. The WHY text per hold is the orchestrator's after resolution; I did not verify incompatibilities by execution. **Whether `catalog:` works for this single-importer (no `packages:` field) workspace is UNVERIFIED** — docs describe workspaces; not tested (acquisition-adjacent).

## 9. FORKS for the orchestrator (not picked)
F1 ai-sdk line: stay v6/3.x (in-specifier maxima pin provider-utils 4.0.51, clears GHSA-866g) vs move to ai 7 / @ai-sdk 4.x (boundary-age, TERAX.md says the app depends on v6 chat semantics).
F2 vitest 4.1.11 (security fix, in-specifier) vs 5.0.0 (major).
F3 typescript 6.0.3 hold vs 7.0.2 (native-binary rewrite, 20 new platform packages).
F4 @babel/core 7.29.7 vs 8.0.5; @types/node 25.x vs 26.x (ties PB-TOOLS Node fork); size-limit+@size-limit/file 12 vs 13; vite-plugin-inspect 11 vs 12.
F5 override targets: keep 0.1.48/0.8.1/0.8.1 with corrected WHY vs move to react-grab 0.2.0 / react-doctor 0.9.13 / deslop-js 0.9.12.
F6 Playwright browsers: accept floating-ref deviation (proposed text §5) vs require a checksum mechanism.

## 10. Unknowns / residuals
1. pnpm 11.9.0 source for lockfile-integrity enforcement not read (docs only).
2. pnpm registry-signature/attestation verification behaviour not researched.
3. Browser-download hash absence = SUSPECTED (static, two versions); linux/Windows artifact paths not HEADed; CDN immutability guarantee not found.
4. Second-level prospective reachability not computed (PB-ADOPTION).
5. Peer optionality (`peerDependenciesMeta`) not read; UNSATISFIED peers may be optional.
6. Licence strings "SEE LICENSE IN LICENSE" ×3 / undefined ×2 unresolved; licence field is registry metadata, not the shipped LICENSE file.
7. "latest eligible" = semver-max; 4 transitives where maintainers tag a lower `latest` (§6).
8. Override necessity today (would unpinned resolution fail?) not executed.
9. catalog applicability to single-importer workspace unverified.
10. OSV/GHSA completeness: advisories unpublished upstream are invisible; OSV `querybatch` pagination asserted absent (script throws on `next_page_token`; did not throw).
11. Tauri JS plugin ↔ Rust plugin version pairing (e.g. plugin-log 2.9.1) not checked — Cargo side is another PB node.
12. Ages at fixed NOW 2026-09-14T21:00:00Z; boundary items (§2) may flip by acquisition time.

## 11. Process notes
- Graphify calls: 1 (`graphify query "frontend package.json pnpm catalog playwright dependencies"`, truncated; used only to locate app/package.json and playwright.config.ts; no absence inferred).
- Validation command run: `python3 -B …/node.py show …/51-2026-09-14-pin-bumps --id PB-FE --comments 100` → exit 0, one record, `comments_total: 0`, status pending, blocked_by PB-TOOLS (PB-TOOLS outcome present with verdict). No test selection (documentary node; record `crates: []`). Builder falsifier/fmt/clippy clauses in the rendered brief are inapplicable to a research node with no crate — not run, stated rather than faked.
- Network: all outbound HTTPS clients (fetch with AbortSignal.timeout, curl --max-time). **No listening socket bound.** No `gh act`, no hosted workflow dispatch.
- Gate refusals received: 3 (`jq … > file` after `cd` into scratchpad; `$D`-variable curl/tar chain; a multi-command `gh api` loop) — each re-expressed as node scripts writing only under scratchpad or as single commands. No repo write attempted or reached.
- Shell-I/O-preference directive (auto-mode block): **NOT received this session** (absence reported).
- Brief contradiction noted: STANDING RULES say do not run node.py; ORCHESTRATOR NOTE explicitly overrides for this node's own status+outcome. Followed the override.

## 12. SELF-AUDIT
| Claim | Backing tool call |
|---|---|
| package.json directs, engines, packageManager | Read app/package.json |
| workspace YAML settings/overrides/comment, no catalog | Read app/pnpm-workspace.yaml; rg catalog |
| lock version, overrides, importer, 1216/1070 | Read pnpm-lock.yaml 1-389; fetch.mjs + analyze.mjs output |
| integrity 1216 match, signatures/attestations counts | analyze.mjs, checks.mjs output |
| release times, ages, deprecated, latest eligible, in-range max | npm packuments (fetch.mjs) → analyze/summarize output, directs.md |
| ≤72h newer directs + eligible-after | node time lookup command output |
| OSV hits, severities, summaries, fixed events, control 5/1 | analyze.mjs + summarize.mjs (api.osv.dev) → advisories.md |
| GHSA cross-check vitest / provider-utils / zod / playwright | gh api /advisories (4 calls) |
| provider-utils exact parent pins, first fixed versions | checks.mjs output |
| override premise refuted (bippy 0.6.1, oxc-parser 0.143.0 times) | checks.mjs + jq on packuments |
| react-scan latest deps, 1.2.0 deprecated, react-doctor 0.9.14 time/deps | checks.mjs + jq |
| npm no-reuse policy quote | WebFetch docs.npmjs.com/policies/unpublish |
| pnpm integrity error / store settings / frozen-lockfile quotes | WebFetch pnpm.io/errors, /settings/store, /cli/install |
| catalog syntax | WebFetch pnpm.io/catalogs |
| CI --frozen-lockfile lines | rg .github/workflows |
| Playwright projects Desktop Chrome | rg app/playwright.config.ts |
| playwright-core tarball sha512 matches, browsers.json content | pw.mjs output |
| CDN mirrors, env override, size-only check | pw2.mjs + rg + Read coreBundle.js 27742-27941, 29190-29249 |
| hash-absence keyword scan + control | rg over 1.61.1/1.63.0 bundles |
| artifact last-modified / md5 header | curl -sSIL (2 calls) |
| prospective first-level deps, NEW names, peers, OSV 0/205 | prospect.mjs output (prospect.md) |
| licences, dist-tag anomalies, boundary list | checks.mjs output |
| no lagom/bage (with control) | rg -c inventory.tsv |
| DL-323 item 1/3, DL-325 content | Read docs/MVP_DECISIONS_LOG.md 13135-13180 |
| PB-TOOLS exclude semantics | node.py show PB-TOOLS (outcome evidence §4d via jq/rg) |
Unbacked claims: none retained; inferences labelled INFERENCE / SUSPECTED / UNVERIFIED.
