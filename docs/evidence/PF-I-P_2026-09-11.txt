VERDICT: SUPPORTED

**PF-I-P executed probe.** Dispatch named no findings path, so this text is the report. I wrote nothing under `docs/` and made no `node.py` call.

**Selected branch:** pnpm 12.3.4 × **V2-none-noallow**, meaning all three overrides and W6–W8 removed, on top of the repo lock. It exits 0, and a re-run from an empty store and cache gave the same lock sha `351530c26e458711e203e8c38f0474bbaa7b367359146241bce5933388df7570`. Its W6–W8-present twin (V2-none-allow) produces the same lock bytes.

## HYPOTHESIS · FALSIFIER
- **H:** on a non-vulnerable pnpm with 4320 strict, the tree resolves with the overrides bumped (0.2.0/0.9.13, no deslop-js) and also with no overrides. W6–W8 do not affect resolution.
- **Falsifiers:**
  - the bump or removal variants exit non-zero (that would be a measured retention cause);
  - any resolved package@version is younger than 72h;
  - the young-version control exits 0, which would mean the gate is inert and the probe proves nothing;
  - the allow/noallow lock sha differ.

## ENVIRONMENT
- Host Darwin arm64, node v26.8.2 (not used: the pnpm 12 exe is native).
- UTC `2026-09-11T09:13:46Z`, cutoff `2026-09-08T09:13:46Z`.
- Repo HEAD moved 75729445→b9aa8f20 mid-session. `git diff --stat` over the 3 app inputs was empty, exit 0.
- Repo input sha256: package.json `64e2da80…67d7`, lock `8163660e…355a`, workspace `403556af…a6`.
- **pnpm identity:**
  - `pnpm-12.3.4.tgz` integrity `sha512-lhqkH7B3…zORUVw==`, matched.
  - `@pnpm/exe.darwin-arm64@12.3.4` integrity `sha512-PAyUol8T…uQeDAw==`, matched. The exe's sha256 is `99ccfa6b57e73c693ec2ec9760a978f063b001df8f462e89fce3a30be3d641f3`, and `--version` printed `12.3.4`.
- **Eligibility rechecked at execution:**
  - pnpm: newest eligible is `12.3.4`, 162.9h old. `12.4.0` and `12.4.1` are still younger than 72h; 12.4.0 becomes eligible at 2026-09-11T11:26:56Z, so PF-V must re-probe then. `newest_eligible_11 11.26.0`.
  - react-grab: 0.2.0, 623.6h. react-doctor: 0.9.13, 220.6h. No younger versions, no deprecations.
- **Advisories:** the npm bulk query returned only GHSA-c59q-g84q-2gj5, GHSA-vq4v-j7r6-jq4m and GHSA-vx52-2968-3vc6, all high `>=11.0.0 <11.11.0`. 12.3.4 is outside that range. Positive control lodash@4.17.15 returned 6.
- 11.9.0 was never downloaded or run. Every variant's `packageManager` was rewritten to `pnpm@12.3.4+sha512.<hex of that tgz>`, with `npm_config_manage_package_manager_versions=false` and `COREPACK_ENABLE_NETWORK=0`.
- **Isolation:** `HOME`, `PNPM_HOME`, `XDG_*`, `TMPDIR`, store, cache and userconfig all pointed under `pfip/iso` (the repro used `pfip/iso-repro1`). `CI=true`; `npm_*`/`pnpm_*`/`corepack_*` stripped from the env. Afterwards `~/Library/{Caches,Preferences}/pnpm` and `~/Library/pnpm` mtimes were unchanged (Jul 7 / May 24 / Sep 11 01:19).
- 11.26.0 was not executed because 12.3.4 succeeded, so it was not needed.

## COMMANDS
Every variant ran `<ROOT>/bin/exe-12.3.4/package/pnpm --dir <ROOT>/runs/12.3.4/<variant> install --lockfile-only --ignore-scripts`, driven by `python3 -B s4_matrix.py` / `s6_controls.py` / `s8_repro.py`. ROOT = `…/scratchpad/pfip`.

## RAW OUTPUT: PF_P_RESOLUTION_MATRIX (pnpm 12.3.4)
Lock base: repo lock copy unless the variant name says `nolock`.

| variant | ws sha256 | exit | stdout/stderr (verbatim) | result lock sha256 | overrides in lock | react-grab / react-doctor / deslop-js / bippy / oxc-parser | pkgs (+add/−rem vs repo) |
|---|---|---|---|---|---|---|---|
| V0-cur-allow (repo ws bytes) | 403556af… | 0 | `? Verifying lockfile against supply-chain policies (1216 entries)...` `✓ Lockfile passes supply-chain policies (1216 entries in 5.5s)` `Done in 6.4s using pnpm v12.3.4` | d12b27ea… (project doc == repo lock, `true`) | 0.1.48/0.8.1/0.8.1 | 0.1.48 / 0.8.1 / 0.8.1 / 0.5.41,0.5.43 / 0.135.0,0.138.0 | 1216 (+0/−0) |
| V0-cur-noallow | d9df3328… | 0 | `✓ …(verified 1m ago)` `Done in 60ms` | d12b27ea… | same | same | 1216 |
| V1-bump-allow | 3a7876cc… | 0 | `✓ …(verified 1m ago)` `[WARN] 1 deprecated subdependencies found: node-domexception@1.0.0` `Done in 4.7s` | 26c27b8a… | 0.2.0/0.9.13 | 0.2.0 / 0.9.13 / — / 0.5.41,0.6.1 / 0.135.0,0.146.0 | 1222 (+63/−57) |
| V1-bump-noallow | 999df614… | 0 | same WARN, `Done in 290ms` | 26c27b8a… | same | same | 1222 |
| V2-none-allow | 9c2191c8… | 0 | same WARN, `Done in 294ms` | 351530c2… | {} | 0.2.0 / 0.9.13 / — / 0.5.41,0.6.1 / 0.135.0,0.146.0 | 1222 (+63/−57) |
| **V2-none-noallow** | 3332a15b… | 0 | same WARN, `Done in 291ms` | **351530c2…** | {} | same | 1222 |
| F0-cur-allow-nolock | 403556af… | 0 | `Done in 876ms` | 1ed27127… | 0.1.48/0.8.1/0.8.1 | 0.1.48 / 0.8.1 / 0.8.1 / 0.5.43 / 0.138.0,0.147.0 | 1101 |
| F1-bump-{allow,noallow}-nolock | 3a7876cc… / 999df614… | 0 / 0 | `Done in 246ms` / `240ms` | e9e71077… (both) | 0.2.0/0.9.13 | 0.2.0 / 0.9.13 / — / 0.5.43,0.6.1 / 0.146.0,0.147.0 | 1095 |
| F2-none-{allow,noallow}-nolock | 9c2191c8… / 3332a15b… | 0 / 0 | `Done in 242ms` / `240ms` | 2d6c1241… (both) | {} | same as F1 | 1095 |
| X1-young-exact (V1 + `zod: 4.6.2`) | 42bf2157… | **1** | stderr: `Error: ERR_PNPM_NO_MATURE_MATCHING_VERSION` … `zod@4.6.2 was published at 2026-09-10T21:44:31.022Z, within the minimumReleaseAge cutoff (2026-09-08T09:19:37.351Z)` | d12b27ea… (**lock mutated despite exit 1**) | — | — | — |
| X2-young-disttag (V1 + `zod: latest`, latest=4.6.2 at 11.6h) | 5f612e64… | 0 | `Done in 296ms` | 8019781… | +zod: latest | lock: `specifier: latest` / `version: 4.5.4` | 1221 |
| X3 (as X2, Strict false) | ce48c0fd… | 0 | same | 8019781… | — | zod 4.5.4 | 1221 |
| **REPRO** V2-none-noallow, empty store/cache (`store_entries_before 0 cache_entries_before 0`) | 3332a15b… | 0 | `? Verifying lockfile against supply-chain policies (1216 entries)...` `✓ Lockfile passes supply-chain policies (1216 entries in 7.3s)` `[WARN] 1 deprecated subdependencies found: node-domexception@1.0.0` `Done in 10.6s using pnpm v12.3.4` | **351530c26e458711e203e8c38f0474bbaa7b367359146241bce5933388df7570** | {} | same as V2 | 1222 |

Mapping in the V2 lock (react-scan snapshot deps): `react-grab: 0.2.0(react@19.2.7)`, `react-doctor: 0.9.13(…)`. react-doctor→`bippy: 0.6.1`, `oxc-parser: 0.146.0`. react-grab→`bippy: 0.6.1`.

**Independent checks (`s7_analyze.py`, 2026-09-11T09:21:43Z):**
- `V1_MINUS_OVERRIDES_EQUALS_V2 True` and `F1_MINUS_OVERRIDES_EQUALS_F2 True`: the bumped overrides change nothing but the `overrides:` block.
- `SELECTED_KEYS 1231 NAMES 1078 FETCH_OK 1078 FETCH_ERR 0`, `AGE_CHECKED 1231 MISSING_TIME []`, `YOUNGER_THAN_72H []`.
- Youngest entry: `(154.6, 'playwright-core@1.63.0')`. Oracle positive control: `zod@4.6.2 young= True`.
- `ALLOWBUILDS_TARGETS_PRESENT []`. `INSTALL_SCRIPT_PACKAGES ['fsevents@2.3.2', 'fsevents@2.3.3', 'pnpm@12.3.4']`.
- `DIRECT_DRIFT {"@ai-sdk/openai-compatible": ["2.0.51","2.0.57"], "@codemirror/commands": ["6.10.4","6.11.0"], "@codemirror/search": ["6.7.1","6.7.2"], "@codemirror/state": ["6.7.0","6.7.4"], "@codemirror/view": ["6.43.4","6.43.11"]}`
- `ADDED_PROJECT_PACKAGES 63`. These must join PF-I-F:
  - the 20 `@oxc-parser/binding-*@0.146.0` and 19 `@oxlint/binding-*@1.79.0` platform bindings;
  - `lightningcss@1.33.0` and 11 `lightningcss-*@1.33.0` bindings;
  - `@astrojs/compiler@4.0.0`, `@emnapi/runtime@1.11.2`, `@oxc-project/types@0.146.0`, `@react-grab/cli@0.2.0`, `@shaderfrog/glsl-parser@7.0.1`, `bippy@0.6.1`, `oxc-parser@0.146.0`, `oxlint-plugin-react-doctor@0.9.13`, `oxlint@1.79.0`, `playwright-core@1.63.0`, `react-doctor@0.9.13`, `react-grab@0.2.0`, `yoga-layout@3.2.1`.
  - Plus env-doc entries `pnpm@12.3.4` and 8 `@pnpm/exe.*@12.3.4`.

## OBSERVED vs EXPECTED
- **Retention cause:** the pnpm-workspace.yaml:3-7 comment claims any re-resolution fails without the overrides. The opposite was measured: removal exits 0 with a kept lock (V2) and with a fresh lock (F2). Nothing measured supports keeping V0; it resolves, but only as the control.
- **V1 vs V2:** identical package population. The bumped overrides only duplicate what resolution already picks, and would become holds needing a WHY, a trigger and a DL entry. So V2 is selected.
- **Moving dist-tag risk (for PF-I-STACK):** under 12.3.4 strict, a dist-tag pointing at a version younger than 72h resolved **silently** to the newest mature version: zod `latest` → 4.5.4, exit 0, no warning (X2). The supplement's claim that the tag "evades the 72h age check" is refuted for 12.3.4. What remains: at each re-resolution the resolved version floats with upstream `latest`, and the lock pins it in between. PF-I-STACK owns that.
- **4320 strict gate is live:** X1 exited 1 with ERR_PNPM_NO_MATURE_MATCHING_VERSION.
- **W6–W8:** allow and noallow gave byte-identical locks in all 5 pairs, and none of esbuild, msw or msgpackr-extract is in any resulting population. `--ignore-scripts` plus lockfile-only means no lifecycle script ran. allowBuilds presence proves nothing about script execution.
- **Unexpected findings for downstream:**
  1. pnpm 12 writes a **two-document** lock. It prepends a document with `importers.'.'.packageManagerDependencies.pnpm: 12.3.4` and 9 packages. It is valid multi-doc YAML, but no consumer (hylla-ingest lockfile surface, CI) was checked against it.
  2. A **failed** install still rewrote the lock (X1: exit 1, sha changed from 8163660e to d12b27ea). Lock parsing cannot stand in for exit status.
  3. Changing the overrides also moved 5 direct dependencies within their specs (DIRECT_DRIFT above).

## UNKNOWNS
- 12.4.0 becomes eligible at 2026-09-11T11:26:56Z; PF-V must re-select at bump time.
- Compatibility with lifecycle, runtime and FE was not tested, nor was a frozen install, CI on Node 24.20.0, or the hosted runner. The pnpm 12 default policy for unlisted builds (fsevents, and msgpackr-extract without its explicit `false`) was not executed.
- The multi-doc lock was not checked against Hylla's lockfile ingest surface.
- The WHY-JSON-LOCK and RELEASE-HOSTED rulings are not decided here.

## PROCESS
- Graphify calls: 1.
- **Denied attempts: 2.**
  1. A Bash call using `$P` for the scratch path (mkdir/curl) was denied with: "shell write into the repo denied: make this edit with the Edit or Write tool…". The gate could not see the scratch path inside the unexpanded variable. I redid the download and extraction in Python scripts written with Write, so the gate saw a literal scratch path.
  2. `python3 -c 'import yaml'` was denied. That was my error, since the brief forbids `-c`. I did not retry it.
- No instruction preferring shell I/O arrived this session.
- Nothing was written in the repository and pnpm was never run in `app/`.
- **Scratch to reap:** `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip/` (1.0G). It holds `bin/`, `iso/`, `iso-repro1/`, `runs/12.3.4/*.json` (a full record per variant, including stdout/stderr), `s1_registry.json` and `s1`–`s8` scripts.

`git -C /Users/evanschultz/Developer/hylla/hylla/main status --short` printed nothing (clean, exit 0).
