# PF-S instrument options — observing our GitHub Actions locally

Research pass, access date **2026-09-12** for every URL below. Scope: the five INSTRUMENT keys named
in the PF-S dispatch, recentred per the coordinator's mid-task ruling on **`gh act`** as the ruled
instrument. Read-only pass: no socket bound by the researcher, no release or draft created, no
hosted run spent.

Source labels: **PRIMARY** = the action's / act's own repository at the exact commit our workflows
resolve to, GitHub's own changelog, or the GitHub API itself. **SECONDARY** = anything else.
Verdicts: VERIFIED · REFUTED · PARTIAL · UNVERIFIED.

---

## 0. What our workflows actually pin (re-derived, not recalled)

Read from bytes: `.github/workflows/ci.yml`, `.github/workflows/release.yml`,
`.github/workflows/coverage.yml`.

| Action as written | File:line | Tag resolves to (GitHub API, 2026-09-12) | Latest release (API) |
|---|---|---|---|
| `actions/checkout@v5` | ci.yml:66,116,167 · release.yml:61,138 · coverage.yml:51 | `fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09` | `v7.0.1` (2026-07-20) |
| `actions/setup-node@v4` | ci.yml:178 · release.yml:152 | `49933ea5288caeca8642d1e84afbd3f7d6820020` (self-reported `4.6.2`… see note) | `v7.0.0` (2026-07-14) |
| `actions/upload-artifact@v4` | release.yml:84 · coverage.yml:101 | `ea165f8d65b6e75b540449e92b4886f43607fa02` (`"version": "4.6.2"`) | `v7.0.1` (2026-04-10) |
| `actions/download-artifact@v4` | release.yml:101 | `d3f86a106a0bac45b974a628896c90dbdf5c8093` | `v8.0.1` (2026-03-11) |
| `softprops/action-gh-release@v2` | release.yml:108 | `3bb12739c298aeb8a4eeaf626c5b8d85266b0e65` (`using: "node20"`) | `v3.0.3` (2026-08-30) |
| `tauri-apps/tauri-action@v0` | release.yml:176 | `fce9c6108b31ea247710505d3aaaa893ee6768d4` | `action-v1.0.0` (2026-06-29) |
| `taiki-e/install-action@v2` | ci.yml:133 · release.yml:72 · coverage.yml:78 | `3f74d7c16a4242f1c95561e98edc25d36adb4375` | `v2.87.12` (2026-09-12) |
| `Swatinem/rust-cache@v2` | ci.yml:79,127 · release.yml:69,145 · coverage.yml:71 | `49a0bdc70d2e1b713ca9e2869b211fcce03d3c1c` (`using: "node24"`) | `v2.9.2` (2026-08-06) |
| `pnpm/action-setup@v4` | ci.yml:173 · release.yml:149 | `f40ffcd9367d9f12939873eb1018b921a783ffaa` | — (not queried) |

*Method:* `gh api repos/<r>/git/ref/tags/<tag> --jq .object.sha` and
`gh api repos/<r>/releases/latest`. **PRIMARY (GitHub API).**

**Side findings, reported not fixed (out of my write scope):**
1. **Five of nine pins are one or more MAJOR versions behind latest** (checkout v5→v7, setup-node
   v4→v7, upload-artifact v4→v7, download-artifact v4→v8, action-gh-release v2→v3, tauri-action
   v0→action-v1). HYLLA.md §2 binds the 72h rule to "GitHub Actions versions … exactly as it governs
   `Cargo.toml`", and no `WHY` records these majors. That is a policy finding for the orchestrator.
2. **`ci.yml:22` and `release.yml:15` both direct the reader to `docs/DEPENDENCIES.md` for "verified
   dependency pins". That file does not exist** (`ls docs/DEPENDENCIES.md` → `No such file or
   directory`) — deleted under DL-305. Two stale pointers in workflow comments.
3. `softprops/action-gh-release@v2` runs on `node20`, a runtime GitHub has been migrating off.
   Not investigated further here.

**UNVERIFIED:** I did not confirm setup-node@v4's own `package.json` version string — the read was
denied mid-command by the shell-write hook (see §7) and I did not retry it, because nothing in the
five keys depends on it.

---

## 1. `gh act` — what it is, and the five facts that shape every answer below

Version in play (developer-verified this session, not re-established by me): `gh` 2.100.0,
extension `gh act  nektos/gh-act  v0.2.89`, no bare `act` binary → the invocation is `gh act`.
Docker 29.7.2 installed, daemon not currently running.

`nektos/act` **v0.2.89** exists and is CURRENT: published `2026-06-01T03:22:22Z`, and
`repos/nektos/act/releases/latest` returns the same `v0.2.89`. So the ruled instrument is not stale.
**PRIMARY (GitHub API).** Tag object `434d69682c7a8db2ac913e5dc3e80ba68055d50d`.

All act source quotes below are from `https://raw.githubusercontent.com/nektos/act/v0.2.89/...`,
**PRIMARY**, accessed 2026-09-12.

**F1 — act skips `actions/checkout` by default and copies the working tree instead.**
`cmd/root.go:120`:
```go
rootCmd.PersistentFlags().BoolVarP(&input.noSkipCheckout, "no-skip-checkout", "", false, "Use actions/checkout instead of copying local files into container")
```
`pkg/runner/step_action_remote.go:55-58` and `:160-167`:
```go
if sar.remoteAction.IsCheckout() && isLocalCheckout(github, sar.Step) && !sar.RunContext.Config.NoSkipCheckout {
    common.Logger(ctx).Debugf("Skipping local actions/checkout because workdir was already copied")
    return nil
}
```
```go
if sar.RunContext.Config.BindWorkdir {
    common.Logger(ctx).Debugf("Skipping local actions/checkout because you bound your workspace")
    return nil
}
...
return sar.RunContext.JobContainer.CopyDir(copyToPath, sar.RunContext.Config.Workdir+string(filepath.Separator)+".", sar.RunContext.Config.UseGitIgnore)(ctx)
```
The predicate, `pkg/runner/run_context.go:984-1008`, narrows the skip precisely:
```go
if repository, ok := step.With["repository"]; ok && repository != ghc.Repository {
    return false
}
if repository, ok := step.With["ref"]; ok && repository != ghc.Ref {
    return false
}
return true
```
So a step that pins a *different* `repository:` or `ref:` is NOT skipped and does run the real action.

**F2 — act starts its own cache server by default and injects `ACTIONS_CACHE_URL`.**
`cmd/root.go:681-690`:
```go
const cacheURLKey = "ACTIONS_CACHE_URL"
var cacheHandler *artifactcache.Handler
if !input.noCacheServer && envs[cacheURLKey] == "" {
    cacheHandler, err = artifactcache.StartHandler(input.cacheServerPath, input.cacheServerExternalURL, input.cacheServerAddr, input.cacheServerPort, common.Logger(ctx))
    ...
    envs[cacheURLKey] = cacheHandler.ExternalURL() + "/"
}
```
`--cache-server-addr` defaults to `common.GetOutboundIP().String()`, `--cache-server-port` to
`0` = "a randomly available port" (`cmd/root.go:124-125`). **This binds a listening socket on the
host.** Per the project rule I did not run it; a developer running `gh act` themselves is a
different matter, and the socket is act's, on the host's outbound IP, for the life of the run.

**F3 — act's artifact server is OFF unless you give it a path, and it also binds.**
`cmd/root.go:117-119`: `--artifact-server-path` — "Defines the path where the artifact server stores
uploads and retrieves downloads from. If not specified the artifact server will not start."
`--artifact-server-addr` default `common.GetOutboundIP()`, `--artifact-server-port` default `34567`.
`pkg/artifacts/server.go:278-303`:
```go
if artifactPath == "" {
    return cancel
}
...
server := &http.Server{ Addr: fmt.Sprintf("%s:%s", addr, port), ... }
go func() {
    logger.Infof("Start server on http://%s:%s", addr, port)
    if err := server.ListenAndServe(); ...
```
`ListenAndServe` = **socket bind**.

**F4 — act synthesizes the artifact env vars the actions require.**
`pkg/runner/run_context.go:1077-1093`:
```go
func setActionRuntimeVars(rc *RunContext, env map[string]string) {
	actionsRuntimeURL := os.Getenv("ACTIONS_RUNTIME_URL")
	if actionsRuntimeURL == "" {
		actionsRuntimeURL = fmt.Sprintf("http://%s:%s/", rc.Config.ArtifactServerAddr, rc.Config.ArtifactServerPort)
	}
	env["ACTIONS_RUNTIME_URL"] = actionsRuntimeURL
	env["ACTIONS_RESULTS_URL"] = actionsRuntimeURL
```
and it mints a fake `ACTIONS_RUNTIME_TOKEN` when the host has none. That matters because
`upload-artifact@v4`'s shipped bundle hard-requires both (see §4).

**F5 — a runner label act has no image for is SKIPPED, not failed.**
`pkg/runner/run_context.go:817-823`:
```go
img := rc.platformImage(ctx)
if img == "" {
    for _, platformName := range rc.runsOnPlatformNames(ctx) {
        l.Infof("\U0001F6A7  Skipping unsupported platform -- Try running with `-P %+v=...`", platformName)
    }
    return false, nil
}
```
No `macos`/`windows` string appears anywhere in `cmd/root.go`, `pkg/runner/runner.go` or
`pkg/runner/run_context.go` (`rg` over all three: zero hits except an unrelated
`linux container mount on windows` comment and `self-hosted`). The only special platform value is
`run_context.go:678`: `return image == "" && strings.EqualFold(platform, "-self-hosted")`.
**Consequence for us: `release.yml`'s `macos-latest` and `windows-latest` matrix legs SILENTLY SKIP
under act** — three of four `cli` legs and three of four `tauri` legs — and the run still ends green.
That is exactly the "reported SKIP is not a pass" hazard HYLLA §2.1 names, except act reports it as
an `Infof`, not a verdict token.

Flags cited throughout, all **PRIMARY** from `cmd/root.go` at v0.2.89:
`-l/--list` (71) · `-j/--job` (73) · `-W/--workflows` default `./.github/workflows/` (100) ·
`-e/--eventpath` (88) · `-s/--secret` (78) · `--secret-file` default `.secrets` (108) ·
`--var` (79) / `--var-file` default `.vars` (109) · `--env` (80) · `--input` (81) ·
`-P/--platform` (82) · `-b/--bind` (84) · `--use-gitignore` default `true` (92) ·
`-n/--dryrun` (107) · `--matrix` (98) · `--container-architecture` (113) ·
`--local-repository` (130) · `--action-offline-mode` (127) · `--network` default `host` (128).

---

## 2. CHECKOUT-NO-BIND

**What `gh act` does: it removes the problem rather than solving it.** VERIFIED (F1). By default act
never executes `actions/checkout`; it `CopyDir`s the host working tree into the container, honouring
`.gitignore` (`--use-gitignore`, default true). `-b/--bind` bind-mounts instead of copying, and also
short-circuits the step.

**What that proves:** every step AFTER checkout runs against a realistic workspace. It proves the
workflow's *dependence* on a checked-out tree is satisfied, and nothing about the action.
**What it cannot prove:** anything about `actions/checkout@v5` itself — not `fetch-depth`, not
`fetch-tags`, not `persist-credentials`, not submodules, not the post-job credential removal. Under
the default the action's code path does not run at all.

**To make the action's own code run under act: `--no-skip-checkout`.** The action then executes
inside the container and fetches from a real server URL. `src/url-helper.ts` at
`fbc6f39` (**PRIMARY**, actions/checkout@v5):
```ts
export function getServerUrl(url?: string): URL {
  let resolvedUrl = process.env['GITHUB_SERVER_URL'] || 'https://github.com'
  ...
  // "origin" is SCHEME://HOSTNAME[:PORT]
  return `${serviceUrl.origin}/${encodedOwner}/${encodedName}`
```
act honours an overridden `GITHUB_SERVER_URL` (`run_context.go:971-972`), so redirection is possible
in principle. Two of the candidate redirections are now settled:

* **`file://` via `GITHUB_SERVER_URL` — REFUTED, executed.** `getFetchUrl` returns
  `serviceUrl.origin`, and for the `file:` scheme WHATWG `origin` is the literal string `null`.
  Executed locally (`node -e`, node v26.8.2): `file:///tmp/x => origin: null host: `, versus
  `https://github.com => origin: https://github.com`. So the fetch URL would be `null/owner/repo`.
  The file-URL route through this input **cannot work**, at any act flag setting.
* **`git`'s `url.<base>.insteadOf` rewriting to a local path — VERIFIED, executed, no socket, no
  network.** In this worktree:
  ```
  git -c protocol.version=2 -c "url./Users/evanschultz/Developer/hylla/hylla/main.insteadOf=https://github.com/acme/fixture" ls-remote https://github.com/acme/fixture
  90d30370bfa5821239aa28f64a280414b1e2e23e	HEAD
  90d30370bfa5821239aa28f64a280414b1e2e23e	refs/heads/main
  ```
  git 2.55.0, exit 0. An `https://github.com/...` URL was served entirely from a local filesystem
  path under protocol v2.
  **Two caveats, both from checkout's own source.** (a) checkout writes the SAME config key itself —
  `git-auth-helper.ts:66` `this.insteadOfKey = \`url.${serverUrl.origin}/.insteadOf\`` — and at
  `:135` does `await this.git.tryConfigUnset(this.insteadOfKey, true)` with `globalConfig = true`
  (signature at `git-command-manager.ts:62`), inside `configureGlobalAuth()`. That path is reached
  only for the submodule/ssh leg (`git-source-provider.ts:239`), and it operates on a COPY of the
  global config in `RUNNER_TEMP` (`git-auth-helper.ts:84-101`), not the real one. So a global
  `insteadOf` survives the plain fetch and is stripped for the submodule leg. (b) I did **not**
  execute the rewrite through a `remote.<name>.url` indirection (checkout does
  `git.remoteAdd('origin', repositoryUrl)` then `git.fetch`, `git-source-provider.ts:113-114`); the
  probe that would have shown it was denied by the shell hook and I did not retry — **UNVERIFIED for
  the remote-name indirection specifically.**

**Other act levers, existence VERIFIED, behaviour not executed:**
* `--local-repository` (`cmd/root.go:130`): "Replaces the specified repository and ref with a local
  folder (e.g. `https://github.com/test/test@v0=/home/act/test` or `test/test@v0=/home/act/test`,
  the latter matches any hosts or protocols)". This replaces the **action's source**, so
  `--local-repository actions/checkout@v5=/path/to/stub` lets you substitute an instrumented stub
  and observe exactly which inputs the workflow passes. It does not make the real action fetch
  locally. Requires `--use-new-action-cache` or is implied by the flag's presence
  (`cmd/root.go:649`: `if input.useNewActionCache || len(input.localRepository) > 0 {`).
* `--action-offline-mode`: "If action contents exists, it will not be fetch and pull again."

**Needs:** default route = Docker daemon + a runner image, no network for checkout itself, no socket
bind by the workflow (act still starts its cache server unless `--no-cache-server`, F2).
`--no-skip-checkout` route = network to github.com plus a token for a private repo.

**Honest boundary.** The only fully faithful exercise of `actions/checkout@v5`'s own fetch path is
against a real GitHub server. **Narrowest hosted run:** one `workflow_dispatch` job, `ubuntu-latest`,
a single `actions/checkout@v5` step with the inputs under test plus `git rev-parse HEAD` and
`git log --oneline -5` — minutes of hosted time, no build.

---

## 3. ACTION-CACHE-INSTRUMENT

**`gh act` gives a real, working cache service locally — of the protocol GitHub retired.**

* act's handler serves the **v1** API only. `pkg/artifactcache/handler.go:29,96-103`:
  ```go
  apiPath = "/_apis/artifactcache"
  ...
  router.GET(base+"/cache", h.middleware(h.find))
  router.POST(base+"/caches", h.middleware(h.reserve))
  router.PATCH(base+"/caches/:id", h.middleware(h.upload))
  router.POST(base+"/caches/:id", h.middleware(h.commit))
  router.GET(base+"/artifacts/:id", h.middleware(h.get))
  router.POST(base+"/clean", h.middleware(h.clean))
  ```
  No `twirp` route and no `results.api.v1.CacheService` anywhere in `pkg/artifactcache`. Persistence
  is on disk at `--cache-server-path` (default under act's cache home), so **miss → hit → invalidate
  is genuinely observable across successive `gh act` runs.**
* **Both of our cache consumers take the v1 branch when only `ACTIONS_CACHE_URL` is set**, which is
  exactly what act sets (F2).
  `actions/setup-node@v4` bundle, `dist/setup/index.js:1587,1590-1604` (**PRIMARY**):
  ```js
  return process.env['ACTIONS_CACHE_SERVICE_V2'] ? 'v2' : 'v1';
  ...
  case 'v1':
      return (process.env['ACTIONS_CACHE_URL'] || process.env['ACTIONS_RESULTS_URL'] || '');
  case 'v2':
      return process.env['ACTIONS_RESULTS_URL'] || '';
  ```
  `Swatinem/rust-cache@v2` bundles the same switch — `dist/cache-CTfQoCTL.js:43813` (read through
  the git-blob API; the file is 1.77 MB and raw.githubusercontent 404s it):
  `return process.env['ACTIONS_CACHE_SERVICE_V2'] ? 'v2' : 'v1';`, and the bundle contains both
  `_apis/artifactcache` and `results.api.v1.CacheService` string sets plus `ACTIONS_CACHE_MODE`.
* **The availability guard is a one-line env check, and that is a lever.**
  `actions/setup-node@v4` bundle at `:86-88`: `function isFeatureAvailable() { return !!process.env['ACTIONS_CACHE_URL']; }`
  and `src/cache-utils.ts:307-321`:
  ```ts
  export function isCacheFeatureAvailable(): boolean {
    if (cache.isFeatureAvailable()) return true;
    ...
    core.warning('The runner was not able to contact the cache service. Caching will be skipped');
    return false;
  }
  ```
  So `gh act --no-cache-server` reproduces the **warn-and-continue** degradation path exactly, with
  that verbatim warning, and `gh act` alone reproduces the available path.
* **Key computation and invalidation are fully local and need no service at all.**
  `actions/setup-node@v4` `src/cache-restore.ts`:
  ```ts
  const fileHash = await glob.hashFiles(lockFilePath);
  if (!fileHash) { throw new Error('Some specified paths were not resolved, unable to cache dependencies.'); }
  const keyPrefix = `node-cache-${platform}-${arch}-${packageManager}`;
  const primaryKey = `${keyPrefix}-${fileHash}`;
  ```
  Our `cache-dependency-path: app/pnpm-lock.yaml` (ci.yml:182) feeds that hash directly, so
  "edit the lockfile → key changes → miss" is observable under act, and the miss/hit *decision* is
  the action's own.

**What act cannot prove.** GitHub **shut the legacy cache service down**: "GitHub has migrated
customers to a new cache service and will now be shutting down the old service", with brownouts
"April 1, 2025, 3 p.m. – 7 p.m. UTC" and "April 8, 2025, 2 p.m. – 10 p.m. UTC" and
"turning it off completely on April 15th, 2025" — GitHub Changelog, *Notification of upcoming
breaking changes in GitHub Actions*, published 2025-03-20, **PRIMARY**,
<https://github.blog/changelog/2025-03-20-notification-of-upcoming-breaking-changes-in-github-actions/>,
accessed 2026-09-12. act therefore emulates a protocol hosted no longer serves. A green act cache run
proves the action's KEYING and DECISION logic, not the hosted TRANSPORT.
Additionally, GitHub now scopes cache access per event: "You can now use `cache-mode` to apply
least-privilege access to the GitHub Actions cache at the workflow or job level", with `read`
"the default for low-trust events such as `pull_request_target`" and `write` "the default for
trusted events such as `push`" — GitHub Changelog, *Control GitHub Actions cache access with
cache-mode*, published 2026-09-10, **PRIMARY**,
<https://github.blog/changelog/2026-09-10-control-github-actions-cache-access-with-cache-mode/>,
accessed 2026-09-12. act injects no such mode, so the read-only-cache behaviour our PR runs get
hosted is **not** reproduced locally.
**UNKNOWN:** whether hosted runners today set `ACTIONS_CACHE_SERVICE_V2` (i.e. which branch of that
switch a real run takes), and whether `ACTIONS_CACHE_URL` is still exported hosted at all. I could
not establish it from any primary document; it is observable only by printing the env inside a
hosted job.

**Narrowest hosted run:** one `workflow_dispatch` `ubuntu-latest` job that (a) prints
`ACTIONS_CACHE_URL`/`ACTIONS_RESULTS_URL`/`ACTIONS_CACHE_SERVICE_V2`/`ACTIONS_CACHE_MODE` presence
(names only, never values — they are credentials-bearing), and (b) runs `Swatinem/rust-cache@v2`
plus a 10-second `cargo check -p hylla-model`, twice, to see save-then-hit. Seconds of compute.

---

## 4. ACTION-ARTIFACT-INSTRUMENT

**Byte round-trip: YES under act, with a socket. Hash-mismatch detection: NO under act, provably.**

* Round-trip works because act implements the v4 twirp API.
  `pkg/artifacts/server.go:290-292`: `uploads(router, ...)`, `downloads(router, ...)`,
  `RoutesV4(router, artifactPath, fsys, fsys)`. `pkg/artifacts/artifacts_v4.go:106`:
  `ArtifactV4RouteBase = "/twirp/github.actions.results.api.v1.ArtifactService"`, with
  `CreateArtifact`, `UploadArtifact`, `FinalizeArtifact`, `ListArtifacts`,
  `GetSignedArtifactURL`, `DownloadArtifact` all routed. Combined with F4's synthesized
  `ACTIONS_RESULTS_URL`/`ACTIONS_RUNTIME_TOKEN`, `actions/upload-artifact@v4` and
  `actions/download-artifact@v4` can complete against it. **Requires `--artifact-server-path`, and
  starting that server BINDS A LISTENING SOCKET (F3).** I did not run it.
* The actions hard-require those env vars — verbatim from the shipped bundle,
  `actions/upload-artifact@v4` `dist/upload/index.js:2892-2898` (**PRIMARY**):
  ```js
  function getResultsServiceUrl() {
      const resultsUrl = process.env['ACTIONS_RESULTS_URL'];
      if (!resultsUrl) {
          throw new Error('Unable to get the ACTIONS_RESULTS_URL env variable');
      }
      return new URL(resultsUrl).origin;
  }
  ```
  and the sibling string `Unable to get the ACTIONS_RUNTIME_TOKEN env variable`. So without act (or
  a hosted runner) there is no way to exercise these actions at all — the failure is immediate and
  unambiguous.
* **Digest verification is dead under act. VERIFIED by absence with a positive control.**
  `actions/download-artifact@v4` passes the service-reported digest as the expected hash —
  `src/download-artifact.ts:180`: `expectedHash: artifact.digest` — and only then compares:
  `dist/index.js:2284-2289`
  ```js
  if (options === null || options === void 0 ? void 0 : options.expectedHash) {
      if ((options === null || options === void 0 ? void 0 : options.expectedHash) !== extractResponse.sha256Digest) {
          digestMismatch = true;
  ```
  surfacing at `src/download-artifact.ts:193-197`:
  ```ts
  if (outcome.digestMismatch) {
    core.warning(
      `Artifact '${artifactName}' digest validation failed. Please verify the integrity of the artifact.`
    )
  }
  ```
  act's `listArtifacts` builds `ListArtifactsResponse_MonolithArtifact` with
  `Name`, `CreatedAt`, `DatabaseId`, `WorkflowRunBackendId`, `WorkflowJobRunBackendId`,
  `Size: 0` — and **no digest field** (`pkg/artifacts/artifacts_v4.go:375-387`). Positive control on
  the absence query: `rg 'Digest'` over act's own generated `pkg/artifacts/artifact.pb.go` returns
  **zero hits**, while the same tool returned six `digestMismatch` hits in download-artifact's dist
  — so the zero is a real zero, not a broken query. act's protobuf predates the digest field, so
  `artifact.digest` is `undefined`, `expectedHash` is falsy, and the comparison branch is never
  entered. **A hash mismatch cannot be provoked under act at v0.2.89.**
* **Separate and important for us:** even hosted, a mismatch is `core.warning` — **the job stays
  green.** Any acceptance clause of the form "a corrupted artifact fails the run" is false against
  our pinned `download-artifact@v4`; the observable is a warning annotation.

**What IS observable locally with zero infrastructure:** upload-artifact's *pre-service* behaviour —
glob resolution, `if-no-files-found: warn` (release.yml:90) versus `ignore` (coverage.yml:104),
path-traversal rejection — all decided before the first HTTP call. That needs only the action and an
env with a deliberately absent `ACTIONS_RESULTS_URL`; the run then dies with the verbatim error
above, *after* the glob phase has already logged what it found.

**Narrowest hosted run** for digest behaviour: a `workflow_dispatch` job that uploads a small file,
downloads it in a second job, and prints the computed and expected digests with
`ACTIONS_STEP_DEBUG: true`. Provoking a genuine mismatch hosted is not possible without corrupting
the service's copy, so the honest hosted claim is limited to "digest is present and matches".

---

## 5. ACTION-DRAFT-INSTRUMENT

### 5a. The build/publish boundary in `tauri-action` is explicit in its own source — the unruled boundary is RULED by the action.

`tauri-apps/tauri-action@v0` (`fce9c61`) `src/index.ts:242-244` (**PRIMARY**, read via the GitHub
contents API):
```ts
    } else {
      console.log('No releaseId or tagName provided, skipping all uploads...');
    }
```
guarded by `:178` `if (tagName && !releaseId) {` → `createRelease(...)` and `:211` `if (releaseId) {`
→ asset upload + updater JSON. And `action.yml` exposes `includeRelease` ("Whether to include a
release build or not", default `'true'`) and `includeDebug` (default `'false'`) independently of
`tagName`.

**Therefore: omit `tagName` and `releaseId` and tauri-action BUILDS and PUBLISHES NOTHING** — no
release, no draft, no asset, no updater JSON, and the `artifactPaths`/`appVersion` outputs still get
set. That is the clean separation the dispatch asked about, and it is the action's documented control
flow rather than an inference. Under act it needs no token and touches no API.

`src/index.ts:50-53` additionally gives a second containment lever:
```ts
    const githubBaseUrl =
      core.getInput('githubBaseUrl') ||
      process.env.GITHUB_API_URL ||
      'https://api.github.com';
```

### 5b. `softprops/action-gh-release@v2` can be run with every API call guaranteed to miss the real repo.

Its Octokit is constructed with no explicit `baseUrl` (`src/main.ts:33` `const gh = getOctokit(config.github_token, {` … throttle only), so it inherits the toolkit default:
`actions/toolkit` `packages/github/src/internal/utils.ts:42-44` (**PRIMARY**):
```ts
export function getApiBaseUrl(): string {
  return process.env['GITHUB_API_URL'] || 'https://api.github.com'
}
```
and the **shipped bundle** confirms it, `dist/index.js` at `3bb1273`:
`function uC(){return process.env.GITHUB_API_URL||"https://api.github.com"}`.

act forwards an overridden value — `run_context.go:974-975`:
```go
if rc.Config.Env["GITHUB_API_URL"] != "" {
    ghc.APIURL = rc.Config.Env["GITHUB_API_URL"]
}
```
and exports it (`:1055` `env["GITHUB_API_URL"] = github.APIURL`).

**So the containment recipe is: `gh act push -j publish-cli --env GITHUB_API_URL=https://api.invalid`
(a reserved-by-RFC-2606 TLD that cannot resolve).** Every release API call fails at DNS. It needs no
socket, no listener, no stub server, and it CANNOT reach our repository. What it proves: the action
loaded, resolved its inputs (`draft: true`, `fail_on_unmatched_files: false`, `files: dist/**` from
release.yml:110-113), globbed the asset set, and attempted exactly one create-release call. What it
cannot prove: the API request/response shape, draft semantics, asset attachment, or the
"appends assets and creates the release if it does not yet exist" composition claim in
release.yml:93-94.

`action.yml` also confirms what `draft` means at our pin — "Keeps the release as a draft. Defaults to
false. When reusing an existing draft release, set this to true to keep it draft; omit it to publish
after upload." (`action.yml:18-19`). Note our `release.yml:111` sets `draft: true`, which per that
text keeps it a draft rather than publishing — consistent with the workflow's stated intent
("human reviews, then publishes", release.yml:118).

### 5c. Two act-specific traps on this key

1. **`-j publish-cli` also runs its `needs`.** `pkg/model/planner.go:343-358` walks the dependency
   closure: `jobDependencies[jID] = job.Needs(); newJobIDs = append(newJobIDs, job.Needs()...)`. So
   `-j publish-cli` drags in the whole four-target `cli` matrix (cargo-dist × 4). Use
   `--matrix` to pin one leg, or point `-W` at a trimmed copy of the workflow.
2. **act auto-loads `./.secrets` by default** (`--secret-file` default `.secrets`,
   `cmd/root.go:108`). Neither `.secrets` nor `.vars` nor `.actrc` exists in this worktree today
   (checked). If a contributor ever puts a real `GITHUB_TOKEN` in `.secrets`, a local
   `gh act` on `release.yml` **will** hit the real repository unless `GITHUB_API_URL` is redirected.
   That is the single most dangerous local-run footgun on this key and it should be stated in
   whatever contributor doc lands.

**Narrowest hosted run, if draft semantics must actually be proven:** a `workflow_dispatch` release
job against a **throwaway repository** (not `hylla`), `draft: true`, one 1-byte asset. Nothing about
that needs our repo, so the honest answer is "prove it somewhere else", not "spend a run here".

---

## 6. T4-FALLBACK-OBSERVER

**This is the one key that is fully and deterministically observable, and `gh act` is sufficient.**

`taiki-e/install-action@v2` at `3f74d7c` is a **composite** action; `action.yml` declares:
```yaml
  fallback:
    description: Whether to use fallback (none, cargo-binstall, or cargo-install)
    required: false
    default: 'cargo-binstall'
```
and passes it as `INPUT_FALLBACK` to `main.sh`. **PRIMARY.**

`main.sh` has three distinct, independently forceable branches:

1. **Tool not in the manifest set → binstall fallback.** `main.sh:972-979`:
   ```bash
      # Use cargo-binstall fallback if tool is not available.
      if [[ ! -f "${manifest_dir}/${tool}.json" ]]; then
        case "${version}" in
          latest) unsupported_tools+=("${tool}") ;;
          *) unsupported_tools+=("${tool}@${version}") ;;
        esac
        continue
   ```
   reported at `:1090`: `info "install-action does not support ${unsupported_tools[*]} (updating install-action might resolve this); fallback to ${fallback}"`.
   **Forcing input:** `with: { tool: <any crate with no install-action manifest> }`. A crate name is
   all it takes; nothing about the host must be faked.
2. **Tool supported but the requested version has no prebuilt for the host → same fallback, different
   message.** `main.sh:981-987`:
   ```bash
      # Use cargo-binstall fallback if tool is available but the specified version not available.
      read_manifest "${tool}" "${version}"
      if [[ "${download_info}" == "null" ]]; then
        if [[ "${rust_crate}" == "null" ]] || [[ "${fallback}" == "none" ]]; then
          bail "${tool} is supported but version ${version} for '${host_arch}_${host_os}' is not supported (updating install-action might resolve this)"
        fi
        warn "${tool} is supported but version ${version} for '${host_arch}_${host_os}' is not supported (updating install-action might resolve this); fallback to ${fallback}"
   ```
   **Forcing input:** `tool: cargo-nextest@0.9.1` (an ancient version predating prebuilt manifests) —
   exact version choice UNVERIFIED, pick by reading `manifests/cargo-nextest.json` at the pin.
3. **Fallback disabled → loud refusal.** `main.sh:1078-1079`:
   ```bash
   none) bail "install-action does not support ${unsupported_tools[*]} (updating install-action might resolve this); aborting because fallback is disabled by 'fallback: none' input option" ;;
   ```
   and a fourth, nested degradation at `:1084-1085`:
   `info "cargo-binstall does not provide prebuilt binaries for this platform (${host_arch}); use 'cargo-install' fallback instead"` then `fallback=cargo-install`.

**Why this works under act with no service and no socket:** the whole decision is shell logic over a
JSON manifest shipped inside the action, reading only `INPUT_TOOL`, `INPUT_FALLBACK`, `RUNNER_OS`,
`RUNNER_ARCH`. act supplies all four. The only external dependency is **network egress to download
the fallback installer**, which is ordinary outbound HTTP.

**Caveat worth flagging:** `action.yml` sets
`DEFAULT_GITHUB_TOKEN: ${{ inputs.fallback == 'cargo-binstall' && github.token || '' }}`, and
`main.sh:512-518` reads then unsets it, commenting "setting `fallback: none` (which prevents the
tokens from being set in the first place) remains the best practice from a security standpoint".
So the fallback path is also the path that hands a token to a third-party installer — a security
observation for the pin's `WHY`, not an instrument problem.

**What act cannot prove here:** nothing material. The branch taken, the message, the installer
invoked and the resulting binary are all visible in the local log. This key is DONE locally.

---

## 7. Prerequisite angle — what a contributor must have, and what silently differs

**Must install / run (each item verified above or developer-verified this session):**
1. `gh` + `gh extension install nektos/gh-act` → the invocation is `gh act` (no bare `act`).
2. **A running Docker daemon.** `gh act --list -W .github/workflows/ci.yml` works without it
   (developer-verified); anything that RUNS a job does not — act "uses the Docker API to either pull
   or build the necessary images" (act README, **PRIMARY**,
   <https://github.com/nektos/act/blob/v0.2.89/README.md>).
3. **A first-run image choice.** With no `.actrc` and no `~/.config/act` (both absent here), act
   prompts interactively — `cmd/root.go:716-738`: "Please choose the default image you want to use
   with act: — Large size image: ca. 17GB download + 53.1GB storage, you will need 75GB of free disk
   space… — Medium size image: ~500MB… — Micro size image: <200MB, contains only NodeJS required to
   bootstrap actions, doesn't work with all actions", default `Medium`, writing
   `-P ubuntu-latest=catthehacker/ubuntu:act-latest` into the config file. **Micro will not run our
   workflows** (no Rust, no sudo, no `df`); Medium is the floor, and the honest statement is that
   our Rust tiers need a full cold workspace build inside that container.
4. **On Apple silicon, `--container-architecture linux/amd64`.** act itself warns:
   `cmd/root.go:423` — "You are using Apple M-series chip and you have not specified container
   architecture, you might encounter issues while running act. If so, try running it with
   '--container-architecture linux/amd64'." That means **emulated x86-64**, which for a 567-dep Rust
   workspace is a very different cost profile from hosted `ubuntu-latest`.
5. Optional per key: `--artifact-server-path <dir>` (artifact keys), `--no-cache-server` (to observe
   the degradation path), `--env GITHUB_API_URL=https://api.invalid` (release keys),
   `-e <event.json>` for `release.yml`, which triggers on `push` tags (`release.yml:20-22`) so the
   payload must carry a `refs/tags/v…` ref, `--matrix` to pin one leg.

**What breaks or silently differs if they do not, or even if they do:**
* **`macos-latest` / `windows-latest` legs SKIP silently** (F5) — six of eight `release.yml` matrix
  legs. The run can end green having built nothing for those platforms. `-P macos-latest=-self-hosted`
  (`run_context.go:678`) would run that leg directly on the host outside any container, with all the
  host-contamination that implies; **UNVERIFIED, not executed.**
* **`actions/checkout@v5` never runs** by default, so nothing about our checkout configuration is
  exercised locally (F1, §2).
* **Artifact digest validation never runs** (§4) — an acceptance clause about artifact integrity
  cannot be satisfied under act at all.
* **The cache transport is the retired v1 service** (§3); the hosted `cache-mode` scoping is absent.
* **`Free runner disk` steps are meaningless-to-wrong.** `ci.yml:70` /`coverage.yml:61` `rm -rf`
  paths that do not exist in a container image succeed silently, and `coverage.yml:63-65`'s
  `test "${FREE_GB}" -ge 25` measures the Docker VM's disk, not a hosted runner's. Green here says
  nothing about hosted headroom.
* **act's own cache server binds a host socket by default** (F2). For an AGENT in this project that
  is forbidden; for the developer running `gh act` by hand it is simply act's normal operation, and
  `--no-cache-server` removes it at the cost of the cache tier.
* **`.secrets` auto-loading** (§5c trap 2).
* **`--pull` defaults to `true`** (`cmd/root.go:85`), so every run re-pulls images unless the
  contributor sets otherwise — a bandwidth surprise, not a correctness one.
* **Nothing in act covers the two blind surfaces HYLLA §2.1 already names** (`app/src-tauri`,
  Playwright) beyond what the workflows themselves invoke, and root CI does not invoke them
  (ci.yml has exactly three jobs).

**Honest overall boundary.** `gh act` is a genuine instrument for **workflow wiring, step ordering,
key computation, guard branches, failure-path messages and fallback selection**. It is NOT an
instrument for **the hosted services** (cache transport, artifact digests, release API) nor for
**non-Linux runners**. The four things that remain hosted-only, each with the narrowest run named in
its section, are: checkout's real fetch (§2), the current cache transport and `cache-mode` (§3),
artifact digest presence (§4), and release/draft API semantics (§5b — and that one belongs on a
throwaway repo, not ours).

---

## 8. Process notes the orchestrator should have

* **Graphify-first was honoured** (§7 of HYLLA.md): one `query_graph` call for
  "github actions workflow release binstall install fallback". The graph knows `release.yml` as two
  job nodes (`cli job (cargo-dist matrix build)`, `tauri job (tauri-action desktop bundles)`) and
  nothing about action internals — expected, since graphify indexes code. It contributed no evidence
  used above.
* **`binstall` appears NOWHERE in this repository** — `rg -c -i binstall` over the tree excluding
  `target/` exits 1 (no match). So T4-FALLBACK-OBSERVER is about `taiki-e/install-action`'s internal
  fallback, not about any Hylla-side configuration. If a cascade record says otherwise, the record is
  the defect.
* **Four shell writes were DENIED by the permission hook and I did not route around them.** The
  verbatim refusal each time: *"shell write into the repo denied: make this edit with the Edit or
  Write tool. A shell write leaves no auditable tool call, so the MECHANISM is the boundary — no
  shell form of it is permitted. Report BLOCKED to the orchestrator if Edit/Write cannot express
  what you need."* The denied attempts were `curl -o` into the session scratchpad, and three
  read-only pipelines that the classifier matched on (patterns containing escaped quotes, and one
  `git -c remote.<name>.url=` probe). I substituted `curl` to stdout and the GitHub contents/blob
  APIs. **Consequence, stated as a limit rather than worked around:** I could not stage the compiled
  `dist/index.js` of `actions/checkout@v5` locally, so **no action was EXECUTED in this pass.**
  Every act claim is source-verified, not run-verified. Two probes WERE executed: the `node -e` URL
  origin check and the `git … insteadOf … ls-remote` rewrite.
* **No shell-I/O / auto-mode instruction was received in this session.** Nothing preferring
  `cat`/`sed`/heredocs over the built-in tools arrived, in any of the three known shapes. Reported
  per HYLLA §11 because its absence is only visible if stated.
* I wrote exactly one file, the path the dispatch named. No cascade record was read or written. No
  socket was bound. No git state was mutated.

---

## 9. SELF-AUDIT — every claim against its backing call

| # | Claim | Backing tool call | Verdict |
|---|---|---|---|
| 1 | Our nine action pins, at those file:lines | `Read` ci.yml, release.yml, coverage.yml | VERIFIED |
| 2 | Each floating major tag's commit SHA | `gh api repos/<r>/git/ref/tags/<tag>` | VERIFIED |
| 3 | Latest release + date per action | `gh api repos/<r>/releases/latest` | VERIFIED |
| 4 | `docs/DEPENDENCIES.md` absent; `.actrc`/`.secrets`/`.vars`/`~/.config/act` absent | `ls` (exit 1, per-path errors) | VERIFIED |
| 5 | `binstall` absent from the repo | `rg -c -i binstall` exit 1 | VERIFIED |
| 6 | act v0.2.89 exists, is latest, published 2026-06-01 | `gh api releases/tags/v0.2.89` + `releases/latest` | VERIFIED |
| 7 | `--no-skip-checkout` default false + description | curl `cmd/root.go:120` | VERIFIED |
| 8 | checkout skipped / workdir copied; bind short-circuit | curl `step_action_remote.go:55-58,160-167` | VERIFIED |
| 9 | `isLocalCheckout` repository/ref predicate | curl `run_context.go:984-1008` | VERIFIED |
| 10 | `getFetchUrl` uses `serviceUrl.origin`; `GITHUB_SERVER_URL` default | curl checkout `src/url-helper.ts` | VERIFIED |
| 11 | `file://` origin is `null` → file-URL route unusable | executed `node -e` (node v26.8.2) | REFUTED (the route) |
| 12 | `insteadOf` serves an https GitHub URL from a local path under protocol v2 | executed `git … ls-remote`, exit 0, refs printed | VERIFIED |
| 13 | checkout unsets `insteadOf` only in a temp COPY of global config, submodule leg only | curl `git-auth-helper.ts:66,84-101,127-138`; `git-source-provider.ts:239` | VERIFIED |
| 14 | `remote.<name>.url` indirection honours `insteadOf` | probe DENIED by hook, not retried | UNVERIFIED |
| 15 | act starts a cache server by default, sets `ACTIONS_CACHE_URL`, binds a socket | curl `cmd/root.go:121-125,681-690`; `artifactcache/handler.go:48,96-103,116` | VERIFIED |
| 16 | act cache API is v1 `/_apis/artifactcache` only | curl `handler.go:29,96-103` (no twirp route) | VERIFIED |
| 17 | setup-node@v4 picks v1 unless `ACTIONS_CACHE_SERVICE_V2` | curl `dist/setup/index.js:1587,1590-1604` | VERIFIED |
| 18 | rust-cache@v2 bundles the same switch + both transports + `ACTIONS_CACHE_MODE` | `gh api git/blobs` raw, `dist/cache-CTfQoCTL.js:43813` + string census | VERIFIED |
| 19 | `isFeatureAvailable()` = `!!ACTIONS_CACHE_URL`; warn-and-skip text | curl dist `:86-88`; `src/cache-utils.ts:307-321` | VERIFIED |
| 20 | setup-node primary key = prefix + lockfile hash | curl `src/cache-restore.ts` | VERIFIED |
| 21 | Legacy cache service off completely 2025-04-15, brownout dates | WebFetch GitHub Changelog 2025-03-20 | VERIFIED |
| 22 | `cache-mode` values and per-event defaults | WebFetch GitHub Changelog 2026-09-10 | VERIFIED (env-var NAME not documented there) |
| 23 | Whether hosted sets `ACTIONS_CACHE_SERVICE_V2` today | no primary source found | UNKNOWN |
| 24 | act artifact server off unless `--artifact-server-path`; binds | curl `cmd/root.go:117-119`; `artifacts/server.go:278-303` | VERIFIED |
| 25 | act implements the v4 twirp artifact routes | curl `artifacts_v4.go:106,147-161` | VERIFIED |
| 26 | act synthesizes `ACTIONS_RESULTS_URL`/`ACTIONS_RUNTIME_TOKEN` | curl `run_context.go:1077-1093` | VERIFIED |
| 27 | upload-artifact@v4 throws without those env vars (verbatim) | curl `dist/upload/index.js:2892-2898` + string grep | VERIFIED |
| 28 | download-artifact@v4 compares `artifact.digest`; warns on mismatch (verbatim) | curl `src/download-artifact.ts:176-197`; `dist/index.js:2280-2295` | VERIFIED |
| 29 | act's `ListArtifacts` sets no digest; its proto has no `Digest` field (positive control run) | curl `artifacts_v4.go:375-387`; `rg Digest` on `artifact.pb.go` = 0 vs 6 hits in dl dist | VERIFIED |
| 30 | Hash mismatch is a warning, not a failure, even hosted | same as #28 (`core.warning`) | VERIFIED |
| 31 | tauri-action skips all uploads without `tagName`/`releaseId` (verbatim) | `gh api` contents `src/index.ts:178,211,242-244` | VERIFIED |
| 32 | tauri-action `githubBaseUrl` / `includeRelease` / `includeDebug` inputs | `gh api` contents `action.yml`; `src/index.ts:50-53` | VERIFIED |
| 33 | action-gh-release octokit inherits `GITHUB_API_URL` (src + shipped dist) | `gh api` contents `src/main.ts:33`; `dist/index.js` `uC()`; toolkit `internal/utils.ts:42-44` | VERIFIED |
| 34 | act forwards an overridden `GITHUB_API_URL` | curl `run_context.go:974-975,1055` | VERIFIED |
| 35 | `api.invalid` cannot resolve, so no real repo is reachable | RFC 2606 reserved TLD; **not executed** | PARTIAL |
| 36 | `-j` pulls in the `needs` closure | curl `pkg/model/planner.go:232-249,343-358` | VERIFIED |
| 37 | act auto-loads `.secrets` / `.vars` by default | curl `cmd/root.go:108-109` | VERIFIED |
| 38 | install-action `fallback` input values + default | curl `action.yml` at pin | VERIFIED |
| 39 | Three forcible fallback branches + verbatim messages | curl `main.sh:504-518,972-987,1078-1090` | VERIFIED |
| 40 | `cargo-nextest@0.9.1` specifically triggers branch 2 | not checked against `manifests/` | UNVERIFIED |
| 41 | install-action hands `github.token` to binstall unless `fallback: none` | curl `action.yml` env block; `main.sh:510-518` | VERIFIED |
| 42 | Unmapped runner label → "Skipping unsupported platform", job skipped not failed | curl `run_context.go:817-823`; `rg macos\|windows` = 0 hits in three files | VERIFIED |
| 43 | `-self-hosted` is the only special platform value | curl `run_context.go:678` | VERIFIED |
| 44 | First-run image survey text, sizes, Medium default | curl `cmd/root.go:716-738` | VERIFIED |
| 45 | Apple M-series warning text | curl `cmd/root.go:423` | VERIFIED |
| 46 | act uses the Docker API to pull/build images | curl act `README.md` | VERIFIED |
| 47 | `--pull` defaults to true | curl `cmd/root.go:85` | VERIFIED |
| 48 | Flag inventory (`-l -j -W -e -s -P -b -n --env --input --matrix --local-repository …`) | curl `cmd/root.go:68-132` | VERIFIED |
| 49 | `-P macos-latest=-self-hosted` would run the leg on the host | inference from #43, not executed | UNVERIFIED |
| 50 | setup-node@v4's own package version | read DENIED, not retried | UNVERIFIED |

**Claims deleted before submission:** none required — the two recollections that would have been
fabrications (a `file://` `GITHUB_SERVER_URL` working; act supporting macOS runners) were both tested
and are recorded as REFUTED / VERIFIED-negative above.

**Nothing in this report was executed as a workflow.** The strongest statement available from this
pass is "source-verified at the exact commit we pin". Running `gh act` is the developer's call and
needs the Docker daemon up.
