# Build-disk measurements, 2026-09-19

Measured 2026-09-19 ~08:30-09:05 PDT, read-only. Nothing deleted, no settings changed, no builds run.
Load average at measurement was 19.55 / 25.21 / 21.68, so other agents were building: sizes below are
a moving snapshot, not a quiesced tree. Container/volume UUIDs and disk serials omitted.

Shell note: this repo's command gate refuses `find -exec`, `xargs`, redirects to files, and
arithmetic containing `>`, so sums use `find | while read f; do stat -f %z "$f"; done` loops inside
`bash -c '…'`. Exact commands are given per section.

## 1. Linked test/bin/example targets per crate

Command (from `main/`), per crate dir `C` in `crates/* xtask app/src-tauri mobile/src-tauri`: count
`$C/tests/*.rs` + `$C/tests/*/main.rs`, `src/main.rs` + `src/bin/*.rs` + `src/bin/*/main.rs`,
`examples/*.rs`, `benches/*.rs`, `src/lib.rs`, and `rg -c '^\[\[test\]\]|^\[\[bin\]\]|…' Cargo.toml`.

| crate | lib | tests/*.rs | bins | examples | benches |
|---|---|---|---|---|---|
| hylla-audit | 1 | 0 | 0 | 0 | 0 |
| hylla-bench | 1 | 1 | 4 | 0 | 0 |
| hylla-blob-fs | 1 | 0 | 0 | 0 | 0 |
| hylla-checks | 1 | 3 | 0 | 0 | 0 |
| hylla-cli | 1 | 23 | 1 | 0 | 0 |
| hylla-concept | 1 | 3 | 0 | 0 | 0 |
| hylla-config | 1 | 1 | 0 | 0 | 0 |
| hylla-deps | 1 | 1 | 0 | 0 | 0 |
| hylla-doc | 1 | 0 | 0 | 0 | 0 |
| hylla-enrich | 1 | 2 | 0 | 0 | 0 |
| hylla-fe-api | 1 | 7 | 1 (devserver) | 0 | 0 |
| hylla-findings | 1 | 2 | 0 | 0 | 0 |
| hylla-foundation | 1 | 12 | 0 | 0 | 0 |
| hylla-gdd | 1 | 3 | 0 | 0 | 0 |
| hylla-harness | 1 | 5 | 0 | 0 | 0 |
| hylla-ingest | 1 | 11 | 0 | 0 | 0 |
| hylla-llm | 1 | 1 | 0 | 0 | 0 |
| hylla-log | 1 | 0 | 0 | 0 | 0 |
| hylla-mcp | 1 | 0 | 0 | 0 | 0 |
| hylla-model | 1 | 0 | 0 | 0 | 0 |
| hylla-remote-link | 1 | 4 | 0 | 0 | 0 |
| hylla-runtime | 1 | 6 | 0 | 0 | 0 |
| hylla-search | 1 | 1 | 0 | 0 | 0 |
| hylla-settings | 1 | 4 | 0 | 0 | 0 |
| hylla-skill | 1 | 0 | 0 | 0 | 0 |
| hylla-storage | 1 | 0 | 0 | 0 | 0 |
| hylla-storage-libsql | 1 | 15 | 0 | 0 | 0 |
| hylla-test-support | 1 | 1 | 1 | 0 | 0 |
| hylla-work | 1 | 4 | 0 | 0 | 0 |
| hylla-workflow | 1 | 2 | 0 | 1 | 0 |
| xtask | 0 | 0 | 1 | 0 | 0 |
| app/src-tauri | 1 | 9 | 1 | 0 | 0 |
| mobile/src-tauri | 1 | 0 | 1 | 0 | 0 |
| **TOTAL** | **32** | **121** | **10** | **1** | **0** |

Output line: `TOTAL lib=32 tests=121 bins=10 examples=1 benches=0 linked_test_binaries(lib unit + tests + bins + examples + benches)=164`.

Manifest target entries: `crates/hylla-cli/Cargo.toml` `[[bin]] name="hylla" path="src/main.rs"`;
`crates/hylla-fe-api/Cargo.toml` `[[bin]] devserver required-features=["devserver"]` and
`[[test]] card_answer required-features=["card-answer"]` (both files already counted above). No
`harness=false` / `autotests=false` anywhere. Workspace (`Cargo.toml`: `members = ["crates/*", "xtask"]`,
`exclude = ["app/src-tauri", "mobile/src-tauri"]`): 30 lib + 112 integration-test files + 8 bins + 1
example. Every `tests/*.rs` file is its own linked executable (Cargo auto-discovery).

## 2. Target-dir sizes

Command: `bash -c 'shopt -s nullglob; for D in …; do du -sh "$D"; du -sh "$D"/*; for P in "$D"/debug "$D"/*/debug; do [ -d "$P" ] && du -sh "$P"/*; done; done'`.
No `nextest/` subdir exists in any target dir; `doc/` exists only in `hylla-gate` (4.6M).

### /private/tmp/hylla-gate — 40G

| subdir | size |
|---|---|
| debug | 32G (deps 30G, build 1.5G, incremental 368M, examples 75M, terax 135M, hylla 72M, devserver 52M) |
| llvm-cov-target | 3.7G (debug/deps 3.3G, build 254M, incremental 0B) |
| aarch64-apple-ios-sim | 2.6G (deps 1.8G, libhm_p1_probe_lib.a 324M, libhylla_mobile_lib.a 294M) |
| release | 1.4G |
| doc | 4.6M |

Note: `debug/terax` (135M) and two `terax-*` / `terax_lib-*` test executables in `debug/deps`, plus the
`aarch64-apple-ios-sim` tree, show app and mobile builds have also landed in the workspace gate dir.

Executable analysis (`find debug/deps -maxdepth 1 -type f -perm +111 ! -name '*.*'`, sizes via `stat -f "%z %N"`):

- executables: **770, 12091 MiB** (avg 15.7 MiB); **169 distinct target names** → avg 4.6 hash-copies per name; 193 modified today.
- largest 10: `terax-0638cdfb…` 135, `terax-209bf3d0…` 135, `terax_lib-1aedfaff…` 95, `terax_lib-8ef2c793…` 95, `hylla_cli-f3235bd1…` 79, `hylla_cli-cc53ea8f…` 79, `hylla_cli-bfd85aa0…` 79, `hylla_cli-27eb743a…` 78, `hylla_cli-fcb46d58…` 77, `xfile_ingest-b36dbc99…` 77 (MiB).
- names with >1 hash (top): hylla 21, devserver 17, prompt_group_http 11, hylla_fe_api 11, hg_orch_only_predeser 11, granularity_http 11, devserver_routes_wired 11, content_runtime_reexport 11, then ~20 names at 10, several at 9 and 8.
- rlibs: **2506 files / 585 distinct crates; 489 crates carry >1 hash**. Top: libhylla_storage 21, libhylla_model 19, libhylla_storage_libsql 17, libhylla_llm 17, libhylla_config 17, libhashbrown 17, libserde_json 16, libhylla_settings 16, libhylla_runtime 16, libhylla_ingest 16, libhylla_fe_api 16, libthiserror 15.
- by type in `debug/deps`: `.o` 11287 files 5465 MiB · `.rlib` 2506 / 6754 MiB · `.rmeta` 5208 / 3655 MiB · `.dylib` 270 / 880 MiB · `.a` 7 / 1334 MiB.
- workspace-crate artifacts (`libhylla_*` + `hylla_*.o`, all hashes): 6947 MiB.

`llvm-cov-target/debug/deps`: 150 executables / 2205 MiB (largest `hylla_cli` 76, `hylla` 74, `errors` 73, `hylla_mcp` 72 MiB); only 4 names duplicated (hylla_bench 3, scripted_enrichment_agent 2, hylla 2, devserver 2); rlibs 514 / 460 crates, 48 multi-hash; 0 `.o`; rlib 652 MiB, rmeta 393 MiB.

### /private/tmp/hylla-gate-tauri — 34G

debug 31G (deps 26G, build 3.7G, incremental 1.2G, bundle 168M, terax 168M), release 2.7G.
- executables: **149, 5393 MiB**, **12 distinct names** (terax 33 hashes, terax_lib 14, shell_background 14, log_refusal 14, hg_group_tauri 14, git_operations 14, fs_search 14, remote_server 11, desktop_settings_refusal 9, startup_state_refusal 6, setup_refusal 5); largest `terax-*` 150-168 MiB each.
- rlibs **2422 / 589 crates, 584 multi-hash** (libhylla_fe_api 17, libtauri_utils 14, libhylla_llm 14, libhylla_ingest 14, libhylla_concept 14, libgetrandom 13, tauri plugins 12 each).
- `.o` 13352 / 8073 MiB · rlib 7491 MiB · rmeta 3399 / 2803 MiB · dylib 256 / 1237 MiB · `.a` 4 / 1551 MiB.

### /private/tmp/hylla-gate-mobile — 11G

debug 5.5G (deps 4.2G, build 1.2G), aarch64-apple-ios-sim 3.5G (deps 2.6G, lib .a 321M), aarch64-apple-ios 1.7G (deps 1.3G, lib .a 294M).
Host deps: 3 executables / 22 MiB; rlibs 992 / 285 crates, 239 multi-hash (libtoml 12, libtoml_datetime 11, libthiserror 10); `.o` 1935 / 867 MiB; rlib 1879 MiB; rmeta 924 MiB.

### Lane and mutation target dirs present (all born 2026-09-19)

| dir | size | exes (distinct) | rlibs / distinct crates |
|---|---|---|---|
| hylla-gate-lane-face-id-mobile | 3.9G | 2 (2) | 565 / 260 |
| hylla-gate-lane-fd-u7 | 3.9G | 73 (68) | 651 / 440 |
| hylla-gate-lane-link-harden | 983M | 9 (7) | 138 / 123 |
| hylla-gate-lane-link-harden-mobile | 1.8G | 2 (2) | 305 / 253 |
| hylla-gate-lane-link-harden-tauri | 7.6G | 12 (11) | 840 / 586 |
| hylla-gate-lane-qr-phone-mobile | 6.4G | 2 (2) + ios-sim 204 rlibs | 565 / 260 |
| hylla-gate-mut-FA-1-mobile | 3.8G | 2 (2) | 565 / 260 |
| hylla-gate-mut-FA-2-mobile | 2.1G (growing at measure time) | — | — |
| hylla-gate-mut-LH-1 | 156M | 7 (7) | 71 / 69 |
| hylla-gate-mut-LH-1-mobile | 1.8G | 2 (2) | 305 / 253 |
| hylla-gate-mut-LH-1-tauri | 6.4G | 12 (11) | 691 / 586 |
| bage-gate-lane-a | 1.0G | — | — |

Lane/mut target total ≈ 39.8G. Also: `main/target` 9.9G; `lanes/cas-wt-*` worktrees ~210M each (no target inside).

**Totals in /private/tmp target dirs: standing 85G (40 + 34 + 11) + lane/mut ~40G ≈ 125G.**

## 3. Profile settings and gate env

Root `Cargo.toml`:

```toml
[profile.dev]
opt-level = 0
debug = "line-tables-only"
[profile.dev.package."*"]
debug = false
[profile.debugging]
inherits = "dev"
debug = true
[profile.test]
opt-level = 1
[profile.release]
strip = "symbols"
lto = "thin"
codegen-units = 1
panic = "abort"
```

`main/.cargo/config.toml`: `[build] incremental = false` (+ `xtask` alias). No `~/.cargo/config.toml`.
No linker override anywhere.

`app/src-tauri/Cargo.toml`: `[profile.dev] incremental = true`; `[profile.release] codegen-units=1, lto="fat", opt-level="s", panic="abort", strip=true`.
`app/src-tauri/.cargo/config.toml`: `[build] target-dir = "/private/tmp/hylla-gate-tauri"` (binds only when cwd is `app/src-tauri`).
`mobile/src-tauri`: no `[profile.*]`, no `.cargo/`.

`.config/nextest.toml`: `[profile.default] default-filter = 'not package(hylla-foundation)'` (same for `[profile.ci]`).

HYLLA.md §2.1 gate env: `PATH="/Users/evanschultz/.cargo/bin:$PATH"`, `GATE_TARGET=/private/tmp/hylla-gate`,
`CARGO_INCREMENTAL=0`, `CARGO_PROFILE_TEST_DEBUG=0`; tauri steps use `CARGO_TARGET_DIR=/private/tmp/hylla-gate-tauri`.
Steps that compile: clippy `--all-targets --all-features --workspace` (dev profile), nextest `--no-run` +
6 partitions `--all-features` (test profile), `cargo test --doc`, `xtask coverage` (llvm-cov-target),
`xtask size`, `xtask foundation`, tauri `cargo check --all-targets` + `cargo nextest run`.

## 4. Tools and toolchain

`which sccache cargo-sweep mold ld64.lld lld ld.lld sold smartctl cargo-llvm-cov cargo-nextest`:
sccache, cargo-sweep, mold, sold, lld (on PATH) — **not found**. `/opt/homebrew/bin/smartctl` (7.5),
`/opt/homebrew/bin/cargo-llvm-cov`, `/opt/homebrew/bin/cargo-nextest` (0.9.145).
rustup toolchain ships `rust-lld` plus `gcc-ld/{ld.lld,ld64.lld}` under
`~/.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin/` (not on PATH, not configured).
System linker: `ld -v` → `PROGRAM:ld PROJECT:ld-27037.1`.
`rustc 1.98.1 (48a229cea 2026-09-01)`, `cargo 1.98.1 (797e8a9bc 2026-08-05)`, LLVM 22.1.8, active
`stable-aarch64-apple-darwin` (overridden by `main/rust-toolchain.toml`); `which -a rustc cargo` →
only `~/.cargo/bin`; `/opt/homebrew/bin/rustc` and `/opt/homebrew/bin/cargo` do not exist.
Toolchains installed: stable, nightly.

## 5. Time Machine / APFS

`tmutil listlocalsnapshots /` → 11 snapshots, hourly, `2026-09-18-223724` … `2026-09-19-083818`.
`diskutil apfs listSnapshots disk3s5` → 11, all `Purgeable: Yes`.

`tmutil isexcluded`: `/private/tmp` **[Included]**; `/private/tmp/hylla-gate`, `hylla-gate-tauri`,
`hylla-gate-mobile`, `hylla-gate-lane-fd-u7`, `hylla-gate-mut-LH-1-tauri`, `bage-gate-lane-a`,
`main/target` **[Excluded]**; `hylla/lanes` [Included]. The exclusion is the sticky xattr
`com.apple.metadata:com_apple_backup_excludeItem` (plus `com.apple.fileprovider.ignore#P`) on each
target dir (`xattr -l`), consistent with Cargo marking target dirs it creates.

`tmutil destinationinfo`: one destination, Name "Fancy Prince Backups", Kind Local.
`tmutil latestbackup`: `Failed to mount backup destination … Code=18` (destination not attached).

Inference, not measured: exclusion governs what is copied to the destination; the hourly local APFS
snapshots are volume-level, so blocks of artifacts deleted or overwritten after a snapshot stay
allocated until that snapshot is purged. With the destination unmounted, local snapshots are the
only TM activity.

`diskutil apfs list` (container disk3): capacity ceiling 994.7 GB, in use 910.0 GB (91.5%), not
allocated **84.7 GB (8.5% free)**; Data volume (disk3s5) consumes 884.6 GB, FileVault on.
`df -h /System/Volumes/Data` → 926Gi size, 824Gi used, **79Gi avail**, 92%.
Also mounted: two iOS Simulator runtime containers (17.5 GB, 18.0 GB) on separate disk images.

## 6. SSD writes

`uptime` → up 16 days 1:01 (boot `Thu Sep 3 07:58:42 2026`, measured `Sat Sep 19 08:59:15 PDT 2026`).
`ioreg -r -c IOBlockStorageDriver -k Statistics` (internal disk entry): `Bytes (Write)=6445730762752`,
`Bytes (Read)=9115830919168`, `Operations (Write)=184666358` → **6.45 TB written since boot ≈ 402 GB/day**.
`iostat -Id disk0` → `26.51 KB/t, 573154422 xfrs, 14840661.45 MB` (read+write combined, since boot).
`smartctl -a disk0` (APPLE SSD AP1024Z): Percentage Used **5%**, Available Spare 100%,
Data Units Written **163,546,126 [83.7 TB]**, Data Units Read 496,661,766 [254 TB], Power On Hours 1,618,
Power Cycles 269, Unsafe Shutdowns 15, media errors 0.
Derived: 6.45 TB of the 83.7 TB lifetime (7.7%) was written in the last 16 days.

### Estimated write volume of one gate run (from artifact sizes; no run performed)

- Workspace, per artifact set: test executables 169 distinct × 15.7 MiB avg ≈ **2.6 GiB**; non-exe deps
  (`.o`+rlib+rmeta+dylib+`.a` = 18088 MiB over ~4.3 hashes/crate) ≈ **4.2 GiB** per set;
  coverage tree ≈ **3.7 GiB** (measured single set).
- Tauri: non-exe deps 21155 MiB / ~4.1 hashes ≈ **5.1 GiB** per set + 12 exes × ~36 MiB ≈ 0.4 GiB.
- **From clean: ≈ 17-20 GiB** (workspace test set + coverage set + tauri set + build scripts), before
  the dev-profile clippy rmeta set.
- **After a workspace-crate edit: ≈ 6-8 GiB** (relink ~2.6 GiB test exes + ~2.2 GiB coverage exes +
  ~0.4 GiB tauri exes + rewritten workspace libs/objects).
- Measured churn today (files with mtime ≥ 2026-09-19 00:00 still present; overwritten/deleted bytes
  not counted, so a lower bound): hylla-gate 16908 files / **10130 MiB**, hylla-gate-tauri 37200 /
  **17717 MiB**, hylla-gate-mobile 3851 / **2172 MiB** → ~29.3 GiB; plus ~39.8 GiB of lane/mut target
  dirs born today; plus 18.88 GiB deleted by the sweep (below). Visible build-attributable total
  ≈ **88 GiB**, against ~402 GB/day average whole-disk writes. The remainder is not attributed here
  (overwritten artifacts, swap, other processes); separating it needs a before/after counter sample.

## 7. Lanes and reviewer copies created today

- Git: `git log --since='2026-09-19 00:00' --merges` → **32 merge commits**, 28 distinct lanes merged
  (en-d6, en-w2, en-proof, en-r1, ph-fx1, ph-fx2, ph-m1b, gate-fx, e2e-kanban, lock-fx, desk-lock,
  doc-u, fd-b3, fd-u20, fd-u20b, ph-save, xt-doc, st-ann, llm-tok, fd-b2, sr-kind, in-txt, casdrift,
  lk-decl, desk-layout, md4, qr-desk, qr-phone) + 2 main-into-lane back-merges + 2 other; 67 commits today.
- Live worktrees: 3 (`lanes/cas-wt-face-id`, `cas-wt-fd-u7`, `cas-wt-link-harden`, all born 08:32, locked).
  → **≥31 lanes today.**
- `/private/tmp` dirs born today (`stat -f '%SB %HT %N'`): 13 — 6 `hylla-gate-lane-*`, 5 `hylla-gate-mut-*`,
  `bage-gate-lane-a`, `hylla-fd-b2-data`. `/private/tmp/claude-501`: 101 entries born today, of which
  directories include 5 mutation copies (`mut1-FA-1`, `mut1-FA-2`, `mut1-LH-1`, `mut1-REAP-AUTO`,
  `mut2-REAP-AUTO-2`) and 5 `hv-*`/`ph-save-shots` scratch dirs.
- Sweep log `…/tool-results/bkjaapgvq.txt` (592 lines): **534 `deleted`, 58 `keep`**; deleted total
  **18.88 GiB** = 52 "idle scratch" dirs 15.08 GiB (e.g. `hylla-falsif-slot0` 1.95, `hylla-gi-a3-fals`
  2.00, several falsifier/proof target dirs ~1.6 each) + 361 "old session scratch" 3.80 GiB + 120
  "unit not live" mutation logs ~0 GiB. Kept: 3 standing gate dirs, live lane dirs, recent logs.
  The log carries no timestamps, so it cannot say how many of the swept copies were created today.
