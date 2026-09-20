# Prototype dependency advisory + registry verification

Access date: 2026-09-15. All sources PRIMARY (OSV.dev API, PyPI JSON API, npm registry API).
Method: `POST https://api.osv.dev/v1/query`; `GET https://pypi.org/pypi/<name>/<version>/json`;
`GET https://registry.npmjs.org/<name>`.

Scope note: this closes the §2 advisory gap only. Licence/version-selection findings from the prior
pass are not re-derived here except where the registry response carried the field.

## 0. Positive controls (run FIRST, before trusting any empty result)

An advisory API that returns empty for everything is indistinguishable from a broken one. Two
controls, one per ecosystem.

**PyPI control — `requests` 2.19.1.** Non-empty. Verbatim excerpt of the response:

> `{"vulns":[{"id":"GHSA-9hjg-9r4m-mvj7","summary":"Requests vulnerable to .netrc credentials leak via malicious URLs",`
> `"aliases":["CVE-2024-47081","PYSEC-2026-1872"],"modified":"2026-09-10T03:50:25.139398550Z","published":"2025-06-09T19:06:08Z",`
> `"database_specific":{"cwe_ids":["CWE-522"],"severity":"MODERATE","github_reviewed":true,...}`
> `"affected":[{"package":{"name":"requests","ecosystem":"PyPI","purl":"pkg:pypi/requests"},"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"0"},{"fixed":"2.32.4"}]}]`

**npm control — `lodash` 4.17.15.** Non-empty. Verbatim excerpt:

> `{"vulns":[{"id":"GHSA-29mw-wpgm-hmr9","summary":"Regular Expression Denial of Service (ReDoS) in lodash",`
> `"details":"All versions of package lodash prior to 4.17.21 are vulnerable to Regular Expression Denial of Service (ReDoS) via the `toNumber`, `trim` and `trimEnd` functions.`

**CONTROL VERDICT: PASS, both ecosystems.** The API demonstrably returns advisories for
package-versions that have them, in both `PyPI` and `npm`, through the exact same request shape used
for every query below. Empty results below are therefore real zeros.

## 1. Per-package results

### `watchfiles` 1.2.0 (PyPI)

- **OSV:** response body was exactly `{}` — **zero known vulnerabilities.** No `vulns` key present.
- **Yanked:** `"yanked": false`, `"yanked_reason": null` (from `info`). All 107 files in `urls[]`
  report `yanked: false` — no partially-yanked artifact.
- **Release date:** earliest file upload `2026-05-18T04:30:19.845542Z` (`urls[].upload_time_iso_8601`).
- Registry also carried: `"license": "MIT"`, `"requires_dist": ["anyio>=3.0.0"]` (one runtime dep).

### `websockets` 17.1 (PyPI) — contingency only

- **OSV:** response body was exactly `{}` — **zero known vulnerabilities.**
- **Yanked:** `"yanked": false`, `"yanked_reason": null`. Across all 148 files, `[.urls[].yanked]|any`
  evaluated `false` — no file yanked.
- **Release date:** earliest file upload `2026-08-26T14:55:20.747429Z`.
- Registry also carried: `"license_expression": "BSD-3-Clause"`, `"requires_dist": null` (no declared
  runtime deps). `info.version` echoed back as `"17.1"`, confirming the version string as written
  resolves to a real release.

### `uv` 0.12.13 (PyPI, local install)

- **OSV:** response body was exactly `{}` — **zero known vulnerabilities.**
- **Yanked:** `"yanked": false`, `"yanked_reason": null`; `[.urls[].yanked]|any` = `false` over all
  19 files.
- **Release date:** earliest file upload `2026-09-10T19:25:01.982997Z`.
- Registry also carried: `"license_expression": "MIT OR Apache-2.0"`, `"requires_dist": null`.
- **§2 72h-rule note:** released 2026-09-10, queried 2026-09-15 — ~5 days old, outside the 72h
  window. Compliant.

### `cytoscape` 3.34.3 (npm)

- **OSV:** response body was exactly `{}` — **zero known vulnerabilities.**
- **Deprecated/unpublished:** `versions["3.34.3"]` exists (`exists: true`); the `deprecated` field is
  **absent** (`.versions["3.34.3"].deprecated` → `null`). Not deprecated, not unpublished.
- **Release date:** `time["3.34.3"]` = `"2026-09-07T16:01:53.123Z"`.
- **`dist-tags.latest` = `3.34.3`** — the pin IS current latest.
- **Runtime dependencies: ZERO, CONFIRMED.** `.versions["3.34.3"] | has("dependencies")` → `false`.
  The key is not merely empty, it is ABSENT; the only dependency-shaped key on the manifest is
  `devDependencies`. `peerDependencies` also absent.
- `"license": "MIT"`.
- **§2 72h-rule note:** released 2026-09-07, ~8 days old. Compliant.

### `@cosmos.gl/graph` 3.4.1 (npm)

- **OSV:** response body was exactly `{}` — **zero known vulnerabilities.**
- **Deprecated/unpublished:** `versions["3.4.1"]` exists; `deprecated` field **absent** (`null`).
- **Release date:** `time["3.4.1"]` = `"2026-08-13T15:37:50.147Z"`.
- **`dist-tags.latest` = `3.4.1`** — matches the DL-323 item 3 candidate.
- `"license": "MIT"`. `peerDependencies` absent.
- **Declared direct runtime dependencies: 16.** Verbatim from
  `.versions["3.4.1"].dependencies`:

  ```
  "random":"^4.1.0", "d3-drag":"^3.0.0", "d3-ease":"^3.0.1", "d3-zoom":"^3.0.0",
  "d3-array":"^3.2.0", "d3-color":"^3.1.0", "d3-scale":"^4.0.2", "gl-bench":"^1.0.42",
  "dompurify":"^3.4.13", "gl-matrix":"^3.4.3", "d3-selection":"^3.0.0",
  "@luma.gl/core":"~9.3.6", "d3-transition":"^3.0.1", "@luma.gl/webgl":"~9.3.6",
  "@luma.gl/engine":"~9.3.6", "@luma.gl/shadertools":"~9.3.6"
  ```

  **This is the DIRECT count, not the transitive closure.** A true transitive count requires a
  resolved lockfile; no install was performed, so the transitive total is
  **UNVERIFIED — not retrieved.**

- **Spot advisory checks on four of those direct deps** (versions chosen as the range's stated floor,
  or `dist-tags.latest` where the caret plausibly resolves there — an approximation, stated as such):

  | dep | version queried | OSV |
  |---|---|---|
  | `dompurify` | 3.4.15 (current `dist-tags.latest`) | `{}` — no known vulns |
  | `gl-matrix` | 3.4.3 | `{}` — no known vulns |
  | `gl-bench` | 1.0.42 | `{}` — no known vulns |
  | `random` | 4.1.0 | `{}` — no known vulns |

  The twelve remaining direct deps (eight `d3-*`, four `@luma.gl/*`) were **NOT queried** —
  UNVERIFIED.

## 2. Summary table

| package | ecosystem | version | OSV vulns | yanked / deprecated | release date | verdict |
|---|---|---|---|---|---|---|
| `watchfiles` | PyPI | 1.2.0 | 0 (`{}`) | `yanked: false` | 2026-05-18 | CLEAN |
| `websockets` | PyPI | 17.1 | 0 (`{}`) | `yanked: false` | 2026-08-26 | CLEAN |
| `uv` | PyPI | 0.12.13 | 0 (`{}`) | `yanked: false` | 2026-09-10 | CLEAN |
| `cytoscape` | npm | 3.34.3 | 0 (`{}`) | no `deprecated` field | 2026-09-07 | CLEAN |
| `@cosmos.gl/graph` | npm | 3.4.1 | 0 (`{}`) | no `deprecated` field | 2026-08-13 | CLEAN (direct); transitive UNVERIFIED |

## 3. What this does NOT establish

- **No transitive closure was resolved for either npm package.** `cytoscape` needs none (zero direct
  deps). `@cosmos.gl/graph`'s 16 direct deps pull an unknown further set; only four were spot-checked.
- OSV aggregates GHSA/PYSEC/OSV feeds. A zero here means "no advisory published in the sources OSV
  indexes", never "no vulnerability exists".
- No RUSTSEC query applies — none of these are Cargo deps.
- Version *selection* (is 1.2.0 the right `watchfiles`?) was the prior pass's job and is not
  re-derived here.

## 4. SELF-AUDIT

| # | Claim | Backing tool call | Status |
|---|---|---|---|
| 1 | OSV returns advisories for `requests` 2.19.1 | `POST api.osv.dev/v1/query` PyPI control | VERIFIED (quoted) |
| 2 | OSV returns advisories for `lodash` 4.17.15 | `POST api.osv.dev/v1/query` npm control | VERIFIED (quoted) |
| 3 | `watchfiles` 1.2.0 → `{}` | OSV query | VERIFIED |
| 4 | `websockets` 17.1 → `{}` | OSV query | VERIFIED |
| 5 | `uv` 0.12.13 → `{}` | OSV query | VERIFIED |
| 6 | `cytoscape` 3.34.3 → `{}` | OSV query | VERIFIED |
| 7 | `@cosmos.gl/graph` 3.4.1 → `{}` | OSV query | VERIFIED |
| 8 | `watchfiles` 1.2.0 not yanked, 2026-05-18, MIT, dep `anyio>=3.0.0` | `GET pypi.org/pypi/watchfiles/1.2.0/json` | VERIFIED |
| 9 | `websockets` 17.1 not yanked, 2026-08-26, BSD-3-Clause | `GET pypi.org/pypi/websockets/17.1/json` | VERIFIED |
| 10 | `uv` 0.12.13 not yanked, 2026-09-10, MIT OR Apache-2.0 | `GET pypi.org/pypi/uv/0.12.13/json` | VERIFIED |
| 11 | `cytoscape` 3.34.3 exists, not deprecated, 2026-09-07, latest, MIT | `GET registry.npmjs.org/cytoscape` | VERIFIED |
| 12 | `cytoscape` 3.34.3 has NO `dependencies` key | same registry doc, `has("dependencies")` → `false` | VERIFIED |
| 13 | `@cosmos.gl/graph` 3.4.1 exists, not deprecated, 2026-08-13, latest, MIT, 16 direct deps | `GET registry.npmjs.org/@cosmos.gl%2Fgraph` | VERIFIED |
| 14 | `dompurify` latest = 3.4.15 | `GET registry.npmjs.org/dompurify` | VERIFIED |
| 15 | dompurify 3.4.15 / gl-matrix 3.4.3 / gl-bench 1.0.42 / random 4.1.0 → `{}` | four OSV queries | VERIFIED |
| 16 | Transitive closure of `@cosmos.gl/graph` | none | **UNVERIFIED — not retrieved.** No install performed; no lockfile resolved |
| 17 | 12 remaining `@cosmos.gl/graph` direct deps' advisory state | none | **UNVERIFIED — not queried** |

No claim in this document lacks a backing call except rows 16 and 17, which are labelled UNVERIFIED.
