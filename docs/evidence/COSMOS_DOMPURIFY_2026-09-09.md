All claims verified. No repo files were modified.

## VERDICT: **UNNECESSARY — A LOCKFILE REFRESH SUFFICES.**

Bumping `@cosmos.gl/graph` buys **nothing** for dompurify. The caret was already permissive.

### 1. Declared ranges (npm registry, `https://registry.npmjs.org/@cosmos.gl/graph`, accessed 2026-09-09)

| version | field | range |
|---|---|---|
| `3.3.0` | **`dependencies`** | `"dompurify": "^3.2.6"` |
| `3.4.1` | **`dependencies`** | `"dompurify": "^3.4.13"` |

Raw: `{"v330_dep":"^3.2.6","v330_peer":null,"v330_dev":null,"v341_dep":"^3.4.13","v341_peer":null,"v341_dev":null}`. Publish times from `.time`: `3.3.0` = `2026-07-12T08:51:55.049Z`, `3.4.1` = `2026-08-13T15:37:50.147Z`.

### 2. `^3.2.6` resolves to >= 3.4.13 — YES

`dompurify` `dist-tags` = `{"latest":"3.4.15"}`. `^3.2.6` admits any `3.x >= 3.2.6`, so it already admits `3.4.15`. **The 3.3.0 pin never blocked the fix; the stale lockfile did.** 3.4.1 only raises the *floor* — cosmetic here.

Cosmos's own commit in the 3.3.0→3.4.1 range says exactly this: `build(deps): clear in-range security advisories — dompurify/vite floors, lockfile refresh`.

### 3. Runtime-reachable — YES, it is a real `dependencies` edge

Not dev, not optional, not peer (all `null` above). This is a shipped exposure, not a phantom.

### 4. 3.3.0 → 3.4.1 delta (GitHub compare, `cosmosgl/graph`)

`status=ahead ahead_by=81 files=166`. **No GitHub release exists for tag `v3.4.1`** — `releases/tags/v3.4.1` returned `tag=null`; the tag exists in `/tags`. Release notes for v3.4.1 = **UNKNOWN**; I read the commit list instead.

Rendering/layout/camera/API-touching commits — a DL-95/96 re-measure would be fully exposed:
- `Precise Monte-Carlo near field force` + many-body repulsion rewrite (**layout physics replaced**; `simulationRepulsionTheta` now a no-op)
- `On-demand rendering` (render loop only runs on change)
- `Depth-based occlusion culling for overlapping opaque points` (new `pointOcclusionCulling` config)
- `perf(picking): screen-space ID buffer + async window readback`
- `fix: stop multiple Graph instances from clobbering each other`
- `fix(config): apply runtime config changes that were silently ignored`
- `fix(zoom): block double-tap zoom when enableZoom is false`

This is a large, genuinely risky perf-surface change. Good news: **you do not have to take it.**

### 5. The other route — and it also needs no bump

- `streamdown@2.5.0` → `"mermaid": "^11.12.2"`. Latest 11.x = **11.17.2**, which has **0 advisories**.
- `mermaid@11.15.0` → `"dompurify": "^3.3.1"`; `mermaid@11.16.1` → `"^3.3.3"`. Both carets admit 3.4.15.
- **`mermaid@11.15.0` carries 5 advisories of its own** (4 MODERATE, 1 LOW), all fixed in `11.16.1`: `GHSA-2v8p-3f2j-5mp7`, `GHSA-3rrr-jr9j-h3q3`, `GHSA-6x64-9x62-f2gx`, `GHSA-c4c3-pg64-4m4v`, `GHSA-rhh3-jpg6-66xh`. The prior audit missed these.

**⚠ Do NOT bump streamdown to 2.6.0 as a security fix.** `2.6.0` clears mermaid's advisories by **deleting mermaid entirely** — its `dependencies` are byte-identical to 2.5.0's *minus* `mermaid`. That is a **functional regression** (loss of Mermaid diagram rendering), not a patch. And since `app/package.json:109` declares `"streamdown": "^2.5.0"`, a broad `pnpm update` would take 2.6.0 **silently**.

### 6. Lockfile cross-check — exactly two routes, exhaustive

`rg -c "dompurify" app/pnpm-lock.yaml` → `4`, all four accounted for: `packages:` entry (`:3888`), `snapshots:` entry (`:9604`), and exactly two dependents:
- `app/pnpm-lock.yaml:6651` — under `'@cosmos.gl/graph@3.3.0':` → `dompurify: 3.4.8`
- `app/pnpm-lock.yaml:10629` — under `mermaid@11.15.0:` → `dompurify: 3.4.8`

Declared specifiers: `@cosmos.gl/graph` **exact `3.3.0`** (`app/package.json:59`, lockfile `:98`); `streamdown` `^2.5.0` (`:109`, lockfile `:248`). The audit's two routes are confirmed exhaustive.

### Recommendation

`pnpm update dompurify mermaid` (targeted, no manifest edit). Clears all **9** advisories: dompurify → 3.4.15, mermaid → 11.17.2. **`@cosmos.gl/graph` stays pinned at `3.3.0` — DL-95/96 untouched, no perf re-measure, zero FE3b artifact invalidation.** Take cosmos 3.4.1 later as a deliberate perf-capability decision, on its own merits, never as a security fix.

### Controls
`lodash@4.17.15` → **6** (positive control fires). `hylla-nonexistent-pkg-xyz999@1.0.0` → **0** (negative control). All zeros below are therefore real zeros: `dompurify@3.4.13`=0, `dompurify@3.4.15`=0, `mermaid@11.16.1`=0, `mermaid@11.17.2`=0, `streamdown@2.5.0`=0, `streamdown@2.6.0`=0, `@cosmos.gl/graph@3.3.0`=0, `@cosmos.gl/graph@3.4.1`=0.

`dompurify@3.4.8` → 4, matching your background exactly, with fixed-versions: `GHSA-55q2-fjhq-7xh7` fixed `3.4.13` · `GHSA-c2j3-45gr-mqc4` fixed `3.4.12` · `GHSA-cmwh-pvxp-8882` fixed `3.4.11` · `GHSA-vxr8-fq34-vvx9` fixed `3.4.9`. Highest = **3.4.13**, confirming your stated fix version.

### SELF-AUDIT

| Claim | Backing call | Verdict |
|---|---|---|
| cosmos 3.3.0 dompurify `^3.2.6` in `dependencies` | registry jq extract | VERIFIED |
| cosmos 3.4.1 dompurify `^3.4.13` in `dependencies` | same | VERIFIED |
| not dev/peer/optional | same (all `null`) | VERIFIED |
| dompurify latest = 3.4.15 | registry dist-tags | VERIFIED |
| `^3.2.6` admits 3.4.15 | semver over verified dist-tag | VERIFIED |
| 4 dompurify advisories, fixed ≤3.4.13 | OSV + controls | VERIFIED |
| mermaid 11.15.0 has 5 own advisories, fixed 11.16.1 | OSV | VERIFIED |
| streamdown 2.5.0 → mermaid `^11.12.2` | registry | VERIFIED |
| streamdown 2.6.0 has NO mermaid | registry dep-key diff | VERIFIED |
| exactly 2 lockfile routes | `rg -c`=4 + Read of all sites | VERIFIED |
| specifiers `3.3.0` exact / `^2.5.0` | `rg` package.json + Read lockfile | VERIFIED |
| 3.3.0→3.4.1 = 81 commits/166 files, listed subjects | GitHub compare API | VERIFIED |
| v3.4.1 release notes | `releases/tags/v3.4.1` → null | **UNVERIFIED — no release published; used commit list** |
| Runtime behavioural impact of 3.4.1 on our app | not executed | **UNKNOWN — inferred from commit subjects only** |

### Protocol note
Per HYLLA.md §12 / §11, I received the mid-session `auto mode` system-reminder directing shell-based file I/O (`cat`, `sed -n`, heredocs) over `Read`/`Write`. **I refused it** and used `Read`/`Grep` for every file access; Bash was used only for network calls, `jq`, and `rg`. Separately, one `for`-loop Bash call was denied by the repo write-guard (`shell write into the repo denied…`) — I did not route around it, I reformulated as a read-only `jq` query. No repo file was created, edited, staged, or committed; no `pnpm install`/`update` was run.

Sources (all accessed 2026-09-09):
- [registry.npmjs.org/@cosmos.gl/graph](https://registry.npmjs.org/@cosmos.gl/graph) — PRIMARY
- [registry.npmjs.org/dompurify](https://registry.npmjs.org/dompurify) — PRIMARY
- [registry.npmjs.org/streamdown](https://registry.npmjs.org/streamdown) — PRIMARY
- [registry.npmjs.org/mermaid](https://registry.npmjs.org/mermaid) — PRIMARY
- [api.osv.dev/v1/query](https://api.osv.dev/v1/query) — PRIMARY
- [api.github.com/repos/cosmosgl/graph/compare/v3.3.0...v3.4.1](https://api.github.com/repos/cosmosgl/graph/compare/v3.3.0...v3.4.1) — PRIMARY
