# Build disk, Time Machine and SSD-wear research — 2026-09-19

Research lens (Opus 5, read-only). Access date for every source: 2026-09-19. Toolchain measured:
`rust-toolchain.toml` = `channel = "stable"`; `cargo 1.98.1 (797e8a9bc 2026-08-05)`, `rustc 1.98.1`.
Evidence calls: graphify 1 · Context7 3 (`resolve-library-id sccache` → `/mozilla/sccache`; 2× `query-docs`).
No system setting changed; nothing installed; the only write is this file.

## 0. Measured state of this machine (executed, read-only)

| Probe | Result |
|---|---|
| `smartctl -a disk0` | `APPLE SSD AP1024Z` · `Percentage Used: 5%` · `Data Units Written: 163,530,281 [83.7 TB]` · `Power On Hours: 1,618` · `Available Spare: 100%` |
| `ioreg -c IOBlockStorageDriver … Statistics` (since boot; `uptime` = 16 days 1 hr) | `"Bytes (Write)"=6445066575872` (6.45 TB) · `"Bytes (Read)"=9115131662336` |
| `du -sh /private/tmp/hylla-gate*` | gate 40G · gate-tauri 34G · gate-mobile 11G · 10 lane/mut dirs 0.2–7.6G each |
| `/private/tmp/hylla-gate` breakdown | `debug/` 32G (`deps/` 30G, `build/` 1.5G, `incremental/` 368M) · `llvm-cov-target/` 3.7G · `release/` 1.4G · `aarch64-apple-ios-sim/` 2.6G |
| executables in `hylla-gate/debug/deps` | **770 files, 12.38 GB, but only 169 distinct target stems** → ~4.5 hash variants each (`hylla_fe_api-` ×11, `devserver-` ×17) |
| `.rlib` / `.o` in same dir | 6.92 GB rlib · 5.64 GB `.o` |
| dep-info `.d` paths in `hylla-gate` | 569 files, all under `/hylla/hylla/main/` — no lane worktree currently resolved into it |
| `ls crates/*/tests/*.rs` | 112 integration-test files (hylla-cli 23, storage-libsql 15, foundation 12, ingest 11, fe-api 7 …) |
| `diskutil apfs list` | one container disk3 994.7 GB, **91.2% used**, Data volume 881.8 GB |
| `tmutil listlocalsnapshots /` | 9+ hourly `com.apple.TimeMachine.*.local` snapshots in last ~9 h |
| `tmutil isexcluded /private/tmp` | `[Included]` |
| `sysctl hw.memsize` | 68719476736 (64 GiB RAM) |

**Proportionality (INFERENCE from the rows above):** 6.45 TB / 16 d ≈ **400 GB/day** host writes
(all processes; build share NOT attributed). Lifetime 83.7 TB ↔ 5% used ⇒ vendor-estimated
endurance ≈ 1.5–1.9 PB (5% is integer-rounded: 4.5–5.49%). Remaining ≈ 1.4–1.8 PB ÷ ~146 TB/yr ≈
**10–12 years at the current rate.** ⇒ Disk-FULL and snapshot pinning are the urgent problems; wear
is real but second-order. Ranking below reflects that.

## 1. Findings per claim

### 1.1 Sharing artifacts across worktrees / agents

**F1 — `build.build-dir` is STABLE since Cargo 1.91 — VERIFIED.**
PRIMARY: https://doc.rust-lang.org/nightly/cargo/CHANGELOG.html (Cargo 1.91 (2025-10-30)):
"🎉 Stabilize `build.build-dir`. This config sets the directory where intermediate build artifacts are
stored. … the layout inside `build-dir` is an implementation detail that may change without notice."
PRIMARY config ref https://doc.rust-lang.org/cargo/reference/config.html#buildbuild-dir:
"Default: Defaults to the value of `build.target-dir`" · "Environment: `CARGO_BUILD_BUILD_DIR`" ·
template vars "`{workspace-root}` … `{cargo-cache-home}` resolves to `CARGO_HOME` · `{workspace-path-hash}`
resolves to a hash of the manifest path".
PRIMARY https://doc.rust-lang.org/cargo/reference/build-cache.html: intermediate artifacts
"Stored in the Cargo build-dir"; `<build-dir>/debug/deps/` "Dependencies and other artifacts."
Same changelog, Cargo 1.100 (2026-11-12, unreleased as of today): "Cargo now uses a new directory layout
for intermediate build artifacts. This unblocks feature development such as artifact garbage collection
and cross-workspace caching."
*Consequence:* build-dir only RELOCATES bytes (deps/.o/rlib = the bulk); it does not dedupe them.
Test executables are also in deps/ (INFERENCE from the table row above), so target-dir becomes small.

**F2 — Sharing ONE target/build dir across worktrees of the same repo is UNSAFE today — VERIFIED (open issue).**
PRIMARY rust-lang/cargo#12516 (state=open): "if those workspaces include crates that are path dependencies
with the same name and version and relative-to-the-workspace-path … cargo treats these 2 crates as the same."
PRIMARY rust-lang/cargo#17312 (closed 2026-08-05 as `duplicate`): "With two directories containing the same
package and a shared build-dir, `cargo run` can silently execute a different directory's code. It will
report Finished without compiling …" — reporter hit it with "AI agents in parallel git worktrees".
*Consequence:* every lane is a worktree of THIS workspace (same names, same relative paths), so a shared
dir yields silent false GREEN. This matches HYLLA §11's "poisoned artifact that Cargo reports fresh".
**Do NOT point two worktrees at one target-dir or build-dir.** Measured: `hylla-gate` dep-info currently
names only `main/`, so today's standing dir is not visibly cross-worktree — keep it that way.

**F3 — Cargo has no target-dir GC and no cross-workspace cache; fine-grained locking unstable — VERIFIED.**
`gh api` 2026-09-19: #13136 "Garbage collect whole `target/`" state=open; #5931 "Per-user compiled
artifact cache" state=open; #4282 "More granular locking in cargo_rustc" state=open; #15010 (build-dir
re-organization) closed. #5931 body: "MVP design: cache intermediate artifacts across projects … Only
immutable items (registry, git, not path)". PRIMARY unstable doc
https://doc.rust-lang.org/cargo/reference/unstable.html: "The `-Zgc` flag is used to enable certain
features related to garbage-collection of cargo's global cache within the cargo home directory";
`fine-grain-locking`: "Use fine grain locking instead of locking the entire build cache." (unstable).
*Consequence:* even when cargo ships cross-workspace caching, the MVP excludes path crates (= ours).

**F4 — sccache: the sanctioned cross-workspace sharer — VERIFIED (Context7 + registry).**
Context7 `/mozilla/sccache` "Rust caching limitations": "Certain Rust crates cannot be cached,
specifically those that invoke the system linker such as bin, dylib, cdylib, and proc-macro crates.
Additionally, incrementally compiled crates are not cacheable". Local: "default cache size is 10 gigabytes,
which can be adjusted with `SCCACHE_CACHE_SIZE`. The local storage supports only one sccache server at a
time". Context7 query "absolute path … basedirs": "By default, sccache requires absolute file paths to
match to achieve a cache hit. Users can utilize the SCCACHE_BASEDIRS environment variable … This enables
cache hits across different absolute root paths, such as parallel checkouts".
Cargo book build-cache.html (PRIMARY): "A third party tool, sccache, can be used to share built
dependencies across different workspaces."
Registry (crates.io API): `sccache` 0.18.0 created 2026-09-16T14:34Z, yanked=false, license Apache-2.0;
GitHub release v0.18.0 2026-09-14; **0.18.0 is <72h old today → HYLLA §2 says take 0.17.0
(GitHub release 2026-07-29)**. OSV: only `GHSA-x7fr-pg8f-93f5` ("privilege escalation if server is run
as root", fixed 0.4.0) — not applicable. Positive control: OSV `time@0.1.43` returned
`RUSTSEC-2020-0071`, so the query shape works.
*Consequence:* sccache is content-hashed (safe across worktrees, unlike F2) and repo already has
`incremental = false` (`.cargo/config.toml`), so rlibs of both registry deps AND workspace lib crates are
cacheable. **Test executables (12.4 GB of the gate) are link outputs and NOT cacheable.** A hit still
writes the output into each lane's dir, so sccache saves CPU and compile-temp writes, not per-lane disk.
Which `SCCACHE_BASEDIRS` release introduced it: UNVERIFIED (release notes mention "basedir" in v0.14.0,
v0.16.0, v0.18.0 — confirm 0.17.0 honours it by probe).

**F5 — cargo-sweep — VERIFIED (registry) / PARTIAL (semantics).**
crates.io: 0.8.0, 2025-10-11, yanked=false, MIT; OSV `{}` (control above). README (via fetch, SECONDARY
summary of PRIMARY): options `--stamp`/`--file`, `--time 30`, `--installed`, `--toolchains`,
`--maxsize 10GiB` "shrinks the target directory until it is below" limit. Access-time based (fetch
summary; macOS atime behaviour UNVERIFIED — prefer `--stamp`/`--file`, which uses a marker).

### 1.2 Reducing artifact size and write volume

**F6 — Feature-set variance multiplies artifacts — VERIFIED (doc) + MEASURED.**
PRIMARY unstable.html `resolver.feature-unification`: "Default: `"selected"`" — "`selected`: Merge
dependency features from all packages specified for the current build." `workspace` mode is unstable
(RFC 3692, tracking #14774). cargo-hakari docs (docs.rs, SECONDARY-ish, author = nextest maintainer):
"the feature set of a package affects everything that depends on it, so `syn` being built with a slightly
different feature set than before would cause *every package that directly or transitively depends on
`syn` to be rebuilt.*" Claimed "up to 1.7x" cumulative. cargo-hakari 0.9.39 created **2026-09-19** →
inside 72h window; previous stable only.
MEASURED: 770 executables / 169 stems in the gate dir ⇒ ~78% of executable bytes (~9.6 GB, INFERENCE:
proportional) are stale variants from `-p X` vs `--workspace --all-features` vs profile differences.

**F7 — One integration-test binary per crate — VERIFIED (blog, PRIMARY author).**
matklad, "Delete Cargo Integration Tests", 2021-02-27,
https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html: "for *each* file in the tests
directory, Cargo runs the equivalent of `rustc --test …`"; cargo's own suite after consolidation: "The time
to compile the test suite decreased 3x. The size of on-disk artifacts decreased 5x." Layout
`tests/it/main.rs` + modules. *Hylla:* 112 files → ~15 binaries; each exe statically links libsql-ffi,
grammars, pdfium, rustls (HYLLA §11). INFERENCE: ~95 fewer ~16 MiB links ≈ 1.5 GB per build variant and
the same per full relink.

**F8 — test profile applies to deps; overrides precedence — VERIFIED.**
PRIMARY https://doc.rust-lang.org/cargo/reference/profiles.html: "The `test` profile inherits the settings
from the `dev` profile." · "The selected profile applies to all Cargo targets" · precedence "1.
`[profile.dev.package.name]` 2. `[profile.dev.package."*"]` … 4. `[profile.dev]`". Repo `Cargo.toml`:
`[profile.dev] opt-level = 0, debug = "line-tables-only"`, `[profile.dev.package."*"] debug = false`,
`[profile.test] opt-level = 1`. HYLLA §11 already measured `debug/deps` 2.24× from this. Whether making
dev and test settings identical lets them SHARE dep artifacts (i.e. profile name excluded from the
metadata hash): **UNVERIFIED — needs a probe.**

**F9 — split-debuginfo on macOS — VERIFIED.**
Cargo profiles: "The default value for this option is `unpacked` on macOS for profiles that have debug
information otherwise enabled." rustc codegen-options
https://doc.rust-lang.org/rustc/codegen-options/index.html: "`unpacked` … On macOS this means the original
object files will contain debug information." "`off` … On macOS this options prevents the final execution
of `dsymutil`". Debug levels: "`0`, `false`, or `"none"`: no debug info at all".
*Consequence:* the 5.64 GB of `.o` in the gate is the unpacked-debuginfo carrier (INFERENCE; HYLLA §11
measured 3.55 GiB of workspace DWARF). `debug = "none"` for `dev`+`test` in agent lanes removes them;
cost = symbol-only backtraces.

**F10 — Linkers — PARTIAL.** wild README: supports "x86-64 on Linux", "ARM64 on Linux" …; "Mach-O
support" listed as future goal — VERIFIED not available on macOS. mold README fetch: lists Linux
architectures, no macOS statement — PARTIAL. Whether a faster linker reduces bytes WRITTEN: INFERENCE
no (the executable is the same size); it only saves time. Not recommended for this problem.

**F11 — prefer-dynamic — VERIFIED (flag), INFERENCE (effect).** rustc: "By default, `rustc` prefers to
statically link dependencies. This option will indicate that dynamic linking should be used if possible".
Would shrink each test exe by moving std out; the big C statics (libsql-ffi, pdfium, grammars) are Rust
rlib-embedded static libs — whether they move into a dylib: UNVERIFIED. High churn; not recommended.

**F12 — codegen-units / incremental — VERIFIED (defaults).** Profiles doc: "The default is **256** for
incremental builds, and **16** for non-incremental builds." Repo already `incremental = false`.

**F13 — nextest archive — VERIFIED.** https://nexte.st/docs/ci-features/archiving/: archive holds "All
test binaries", "Dynamic libraries that test binaries might link to", "Build script output directories";
"Archives do not include the source code"; runs "without recompilation". Local `cargo-nextest 0.9.145`.
*Use:* the gate builds once (`cargo nextest archive`), and read-only reviewers/probes run the SAME
binaries from the archive (`--archive-file`, `--workspace-remap`) instead of rebuilding in their own
`hylla-gate-mut-*` dir. Useless for a mutating falsifier (it must rebuild its mutant).

### 1.3 Time Machine local snapshots and scratch placement

**F14 — Local snapshots are whole-volume, hourly, ~24h — VERIFIED.**
Apple Support "About Time Machine local snapshots" https://support.apple.com/en-us/102154 (PRIMARY):
"Time Machine saves one snapshot of your startup disk approximately every hour" · "keeps it for 24 hours.
It keeps an additional snapshot of your last successful Time Machine backup until space is needed." ·
"Your Mac counts the space used by snapshots as available storage." · "Time Machine automatically deletes
snapshots as they age or as space is needed". `man tmutil` (Darwin 25.6, PRIMARY): `localsnapshot` —
"Create new local Time Machine snapshots of all APFS volumes included in the Time Machine backup."
Eclectic Light (SECONDARY), 2022-02-15: "snapshots retain everything on each volume, including items which
are in TMA's list of exceptions." 2026-09-09 "Take control of snapshots": "APFS snapshots are always of
whole volumes. … backup utilities can exclude them from taking up space in their backups, they can't
exclude them from their snapshots."
*Consequence:* `/private/tmp` lives on the Data volume, so **`tmutil addexclusion` on a build dir does
NOT keep its deleted bytes out of local snapshots.** Up to ~24h × ~400 GB/day of churn can be pinned —
consistent with the observed 99%.

**F15 — A separate APFS volume excluded from TM gets no TM snapshots — VERIFIED (man + secondary).**
`man tmutil`: volume exclusion "track[s] volumes based on file system UUID … The -v option configures
volume exclusions. Both require root and Full Disk Access privileges. The -v option is the only supported
way to exclude or unexclude a volume". Combined with `localsnapshot` "of all APFS volumes included in the
Time Machine backup" ⇒ an excluded volume is not snapshotted. Eclectic Light 2022: "put them on a separate
volume which isn't backed up at all, so doesn't have snapshots taken."
`man diskutil` `apfs addVolume … [-reserve reserve] [-quota quota] … [-nomount] [-mountpoint mountpoint]`:
"APFS Volumes have no fixed size; they allocate backing store on an as-needed basis. … You can also specify
the quota parameter to limit your volume's file usage to a maximum amount; no more than that many bytes will
be available for file data, even if there is otherwise enough space in the parent APFS Container."
Also: "The new APFS Volume will be unencrypted unless you specify one of the passphrase options" and "On
machines that support hardware encryption, the on-disk-device data for local volumes is encrypted even if
FileVault is not enabled".
*Consequence:* a quota'd sibling volume (a) never pins deleted build bytes, (b) CANNOT fill the boot
container past its quota — a hard disk-full guard. It does NOT reduce SSD writes (same container, same
NAND) — INFERENCE.

**F16 — RAM disk — VERIFIED (mechanism), INFERENCE (fit).** `man hdiutil`: `NUMSECTORS=128000  # a
sector is 512 bytes` / `hdiutil attach -nomount ram://$NUMSECTORS`; "WARNING: ram:// images use wired
memory when attached in-kernel." Machine RAM 64 GiB; the gate dir alone is 40 GB and one tauri lane
7.6 GB. INFERENCE: a RAM disk fits at most one small scratch tree (e.g. a single lane's `incremental`-free
build-dir ≤ ~12 GB) and competes with ~30 agents + rustc's own memory; volatile across reboot. Zero SSD
writes for what lives there. Speed numbers: UNVERIFIED (none retrieved).

### 1.4 SSD wear

**F17 — NVMe counters — VERIFIED (SECONDARY mirror of NVMe spec).** libnvme `nvme_smart_log(2)`
https://manpages.debian.org/testing/libnvme-dev/nvme_smart_log.2.en.html: Percentage Used "Contains a
vendor specific estimate of the percentage of NVM subsystem life used … The value is allowed to exceed
100"; Data Units Written "reported in thousands (i.e., a value of 1 corresponds to 1000 units of 512 bytes
written)" and "does not include metadata". NVMe spec itself: not retrieved (paywall-free copy not fetched).

**F18 — Apple publishes no TBW — PARTIAL.** Eclectic Light 2022-12-13
https://eclecticlight.co/2022/12/13/estimating-the-remaining-life-of-a-macs-internal-ssd/ (SECONDARY):
"when assessing the remaining life of a Mac's internal SSD, if it's NVMe, use SMART indicator 05 as the
percentage of the life used." and "Data Units Written isn't a complete account of all data written to the
SSD. It excludes metadata and may exclude writes performed by the SSD itself for wear-levelling purposes."
The verbatim "Apple does not publish TBW" sentence was NOT in the retrieved text — the absence claim is
UNVERIFIED; use the device's own Percentage Used (this machine: 5%) instead of a TBW figure.

**F19 — How to measure build writes without root — MEASURED method.** `ioreg -c IOBlockStorageDriver -r
-w0 -k Statistics` → `"Bytes (Write)"` is readable unprivileged (executed above). Delta before/after a
gate run on a quiet machine = build write volume (other processes add noise; repeat). `smartctl` gives
the NAND-host counter at 512,000-byte granularity. `fs_usage -w -f diskio` attributes writes per process
but requires root — not executed.

## 2. Ranked recommendations

| # | Change | Disk saving | Write saving | Cost | Risk | Verify |
|---|---|---|---|---|---|---|
| 1 | **Dedicated APFS volume for ALL cargo scratch** (`diskutil apfs addVolume disk3 APFS HyllaBuild -quota 250g -mountpoint /Volumes/HyllaBuild`, then `sudo tmutil addexclusion -v /Volumes/HyllaBuild`; move gate/lane/mut dirs + sccache dir there) | Deleted build bytes freed immediately (no 24h pin); quota makes 99%-full impossible | none directly | one-time; developer runs sudo; path change in `reap.py`/§2.1/§11 | quota hit fails builds loudly (desired); volume unencrypted w/o passphrase but hardware-at-rest encrypted (F15) | `tmutil listlocalsnapshots /Volumes/HyllaBuild` empty after hours; `tmutil isexcluded` → `[Excluded]`; `df` of Data volume stable while builds churn |
| 2 | **One invocation shape everywhere** (lanes/reviewers/gate all `--workspace --all-features` for test+clippy; no `-p` test builds in shared dirs) or cargo-hakari workspace-hack | MEASURED ~78% of exe bytes are variants (~9.6 GB in gate); similar in rlibs | large: stops rebuild cascades F6 | brief/tooling change; hakari adds a crate (pin previous stable, 0.9.39 <72h) | `--workspace` builds more per iteration | count `distinct stems` vs exes in deps (method §0) → ratio → ~1.0–1.5 |
| 3 | **Sweep stale variants per dir** — `cargo sweep --stamp` before a gate, `--file` after (or `--maxsize`) | the ~9.6 GB above, recurring | none (deleting is metadata) | install cargo-sweep 0.8.0 (MIT, no advisory) | atime semantics on macOS UNVERIFIED → use stamp mode | `du` before/after; next gate still green without rebuild |
| 4 | **Consolidate `tests/*.rs` → `tests/it/main.rs` per crate** (hylla-cli 23, storage-libsql 15, foundation 12, ingest 11 first) | ~1.5 GB per variant (INFERENCE); cargo saw 5× (F7) | every relink of ~95 fewer 16 MiB exes | mechanical builder work, per crate | nextest per-binary isolation assumptions; `required-features` targets (fe-api devserver) stay separate | exe count + `du debug/deps`; wall-clock of `nextest --no-run` |
| 5 | **sccache (0.17.0 until 0.18.0 clears 72h) with `SCCACHE_BASEDIRS` = worktree roots, `SCCACHE_DIR` on the volume from #1, `SCCACHE_CACHE_SIZE` ≈ 30G** | new lanes don't recompile registry deps or unchanged workspace libs; cache itself costs ≤ cap | compile temporaries avoided; outputs still written per lane | env in `.cargo/config.toml` `build.rustc-wrapper`; single server per user (F4) | links (tests, bins, proc-macros) never cached; cache poisoning risk low (content-hashed) | `sccache --show-stats` hit rate on 2nd lane build; ioreg write delta per lane build |
| 6 | **`debug = "none"` for dev+test in lane/mut dirs** (env `CARGO_PROFILE_TEST_DEBUG=0` already in gate; `[profile.dev] debug` via env for lanes; `profile.dev.package."*"` already false) | removes unpacked `.o` DWARF (5.6 GB `.o` in gate; HYLLA §11: 3.55 GiB) | same | backtraces lose line numbers; `profile.debugging` remains for humans | low | `find deps -name '*.o'` size; gate still green |
| 7 | **Probe then decide `[profile.test] opt-level = 1`** (F8): move to `[profile.dev.package."*"] opt-level = 1` so dev and test deps are identical | up to ~30% of `debug/deps` (HYLLA §11 measured 2.24×) | same | wall-clock measurement first (HYLLA §11 says so) | slower tests if workspace crates lose opt-level 1 | UNVERIFIED whether identical dev/test share hashes — probe: build+test, count dep rlib variants |
| 8 | **nextest archive for read-only reviewers/probes** (F13) | each read-only reviewer skips a 1–8 GB `hylla-gate-mut-*` build | same | tooling in supervise/brief | archive must match reviewed SHA; mutating falsifiers still build | reviewer dir count/size drops; archive SHA recorded |
| 9 | **RAM disk for ONE hot small tree only** (e.g. Sol mutation copies' build-dir if ≤12 GB) | — | zero SSD writes for that tree | wired RAM out of 64 GiB | OOM pressure with 30 agents; lost on reboot | `vm_stat`; ioreg write delta |
| — | NOT recommended: shared target/build dir across worktrees (F2, silent false green) · faster linker for writes (F10) · prefer-dynamic (F11) · `-Zgc` (global cache only, F3) | | | | | |

## 3. Target layout

```
/Volumes/HyllaBuild            APFS sibling volume, -quota 250g, tmutil -v excluded, no TM snapshots
  sccache/                     SCCACHE_DIR, SCCACHE_CACHE_SIZE=30G, SCCACHE_BASEDIRS=<main>:<cas-wt root>
  gate/                        standing workspace gate (was /private/tmp/hylla-gate)      — main/ ONLY
  gate-tauri/  gate-mobile/    standing app gates                                         — main/ ONLY
  lane/<name>[-tauri|-mobile]/ one per worktree (never shared: cargo#12516/#17312), reaped at merge
  mut/<unit>/                  mutating falsifiers only; read-only reviewers use gate's nextest archive
  archive/<sha>.tar.zst        `cargo nextest archive` of the gate build, reused by reviewers/probes
```
Rules: every dir invoked with one shape (`--workspace --all-features`); `cargo sweep --stamp/--file`
around each gate; `debug = "none"` in lanes/mut; incremental stays off (sccache needs it off, F4).
Budget check (INFERENCE): gate 40 + tauri 34 + mobile 11 today → ~30–40 after #2/#3/#6; ~8 lanes × ~5 +
sccache 30 → fits 250 G quota with headroom.

## 4. Forks for the orchestrator (not picked here)
1. Quota size and whether the developer will run the two sudo/Full-Disk-Access commands (#1).
2. cargo-hakari (adds a workspace crate, 72h-blocked today) vs discipline-only single invocation shape (#2).
3. `[profile.test] opt-level = 1` disk-vs-wall-clock trade (#7) — needs the probe first.

## 5. Self-audit

| Claim | Backing call | Label |
|---|---|---|
| toolchain stable / cargo 1.98.1 | Bash `cat rust-toolchain.toml; cargo --version` | VERIFIED |
| repo profiles, incremental=false | same Bash (`rg Cargo.toml`, `.cargo/config.toml`) | VERIFIED |
| SMART 83.7 TB / 5% / 1618 h | Bash `smartctl -a disk0` | VERIFIED |
| 6.45 TB written in 16 d | Bash `ioreg …`, `uptime` | VERIFIED |
| ~400 GB/day, 10–12 yr remaining | arithmetic on the two above | INFERENCE |
| gate dir sizes / breakdown | Bash `du -sh` ×2 | VERIFIED |
| 770 exes / 169 stems / 12.38 GB; rlib 6.92, .o 5.64 GB | Bash `find … -exec du`, stem count | VERIFIED |
| ~78% exe bytes are variants | proportional arithmetic | INFERENCE |
| gate dep-info only from main/ | Bash `rg -g '*.d'` | VERIFIED (current files only) |
| 112 integration test files | Bash `ls crates/*/tests/*.rs` | VERIFIED |
| container 91.2% used; hourly snapshots; /private/tmp [Included] | Bash `diskutil apfs list`, `tmutil` | VERIFIED |
| build-dir stable 1.91; config vars | WebFetch CHANGELOG, config.html | VERIFIED |
| build-dir holds deps/incremental/build | WebFetch build-cache.html | VERIFIED |
| Cargo 1.100 new layout | WebFetch CHANGELOG | VERIFIED (future-dated release) |
| shared dir across worktrees unsafe | `gh api` #12516, #17312 bodies | VERIFIED |
| no target GC / per-user cache / fine locking open | `gh api` #13136 #5931 #4282 | VERIFIED |
| -Zgc global-cache only; fine-grain-locking unstable | WebFetch unstable.html | VERIFIED |
| sccache limits, 10 GB default, one server, basedirs | Context7 `/mozilla/sccache` ×2 | VERIFIED |
| sccache 0.18.0 date/license/<72h; OSV + control | Bash crates.io + OSV + GitHub releases | VERIFIED |
| basedirs present in 0.17.0 | release-notes grep only | UNVERIFIED |
| sccache hit still writes output per lane | none | INFERENCE |
| cargo-sweep 0.8.0 MIT, options | Bash crates.io/OSV; WebFetch README | VERIFIED / PARTIAL (atime) |
| feature-unification default `selected` | WebFetch unstable.html | VERIFIED |
| hakari rebuild-cascade quote, 1.7x; 0.9.39 today | WebFetch docs.rs about; Bash crates.io | VERIFIED (fetch-model quote) |
| matklad 3x/5x | WebFetch blog | VERIFIED |
| ~1.5 GB saving from consolidation | arithmetic | INFERENCE |
| test profile inherits dev, applies to all targets, precedence | WebFetch profiles.html | VERIFIED |
| identical dev/test profiles share dep hashes | none | UNVERIFIED |
| split-debuginfo unpacked default macOS; .o carry DWARF | WebFetch profiles.html + rustc codegen-options | VERIFIED |
| .o bytes in gate are DWARF carriers | none | INFERENCE |
| wild Linux-only | WebFetch wild README | VERIFIED |
| mold no macOS | WebFetch mold README | PARTIAL |
| linker does not cut bytes written | none | INFERENCE |
| prefer-dynamic semantics | WebFetch codegen-options | VERIFIED; effect UNVERIFIED |
| codegen-units defaults | WebFetch profiles.html | VERIFIED |
| nextest archive contents/no rebuild | WebFetch nexte.st | VERIFIED |
| TM snapshot hourly/24h/space-as-available | WebFetch support.apple.com/102154 | VERIFIED |
| snapshots whole-volume incl. exclusions | WebFetch eclecticlight 2022, 2026 | VERIFIED (SECONDARY) |
| localsnapshot only of TM-included volumes; -v exclusion needs root+FDA | Bash `man tmutil` | VERIFIED |
| addVolume quota/reserve; unencrypted; hw at-rest encryption | Bash `man diskutil` | VERIFIED |
| separate volume = no SSD write reduction | none | INFERENCE |
| ram:// wired memory; 64 GiB RAM | Bash `man hdiutil`, `sysctl` | VERIFIED |
| RAM disk speed | none | UNVERIFIED |
| NVMe Percentage Used / Data Units definitions | WebFetch libnvme manpage | VERIFIED (SECONDARY) |
| Apple publishes no TBW | WebFetch eclecticlight (quote absent) | UNVERIFIED |
| ioreg rootless write counter method | Bash `ioreg` | VERIFIED |
| fs_usage needs root | none (not run) | UNVERIFIED |

Shell-I/O "auto mode" directive: not received in this session.
