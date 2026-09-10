OPUS FALLBACK LENS — cross-family independence NOT satisfied (codex exhausted).

VERDICT: REFUTED · 2 BLOCKING, 5 MAJOR, 3 MINOR
recorded: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/43-2026-09-08-fe-reachability/FR-plan-qa-falsification-r2.json`

BLOCKING | FR-DT.json:26 | `"app/tests/desktop/native/DesktopUITests.swift"` | Swift driver + `project.pbxproj` (:24-25) owned by FR-DT alone; FR-DT.json:33 requires ONE scenario (Settings + sentinel). Six droplets (FR-GW:31, FR-GM:26, FR-GI:32, FR-KM:30, FR-PE:25, FR-CV:27) each need a *different* native action and own no Swift file — a new XCUITest source cannot be added without pbxproj. Paths cannot build their own acceptance.

BLOCKING | FR-GI.json:32 | `"ORACLE: Native user actions … hylla_list_artifacts, hylla_graph_view, … hylla_trust_list"` | Eleven commands, each with distinct seeded state = eleven observables. DL-241 split; DL-152 makes it an automatic builder BLOCKED. Compounded by :46 conceding the ingest arm may be unrunnable with no clause covering the other ten.

MAJOR | FR-RN.json:153 | `"Every remaining case-insensitive terax occurrence is classified…"` | 14 terax-bearing files under `app/` absent from paths; 7 outside the `:154` docs carve-out. `app/SECURITY.md:7` (`security@terax.app`) and `app/CLAUDE.md:5` fit none of the three permitted classes.

MAJOR | FR-RN.json:164/167 | `"Run node app/scripts/identity-audit.mjs"` / FALSIFIER | Classifier authored inside the droplet it grades; falsifier covers only README/LICENSE. An audit labelling everything "upstream attribution" passes.

MAJOR | FR-RN.json:150 vs FR-DT.json:34 | `"Cargo package and library targets become hylla and hylla_lib"` | Renames the in-bundle executable (`Cargo.toml:2`, `:15` byte-verified) that FR-DT's guard records as executable hash / process identity; FR-RN owns none of FR-DT's instrument files.

MAJOR | FR-RN.json:149 | ORACLE spanning seven identity classes × two packages over 128 paths | sizing `0/0/0/0`, no written reviewability argument for plan-QA to attack (DL-152).

MAJOR | telemetry | all 13 build droplets `0/0/0/0` | unchanged since round 1. Reported, not a refutation ground.

MINOR: FR-KW.json:28 declared-value readback · FR.json:22 names a node id not an observable · 5-deep serial prefix with 10/13 droplets behind FR-RN, whose `blocked_by: FR-DD` shares no file with FR-DD.

Confirmed clean (re-derived, no finding): all 11 commands registered `lib.rs:329-339`; `tauri.conf.json:5` `app.hylla` vs `data_dir.rs:36` `io.hylla.app`; `removeUnusedCommands` true; no application ACL in `capabilities/default.json`; `prompt_group` zero hits in FE, present in `settings_cmds.rs:95-99` and `devserver.rs:1174-1188` so FR-PT's 4 paths suffice on both transports; blocker graph acyclic; every shared file ordered; no `blocked_by` on a terminal record; no fabricated anchor. Read-only throughout.

Process: `brief.py` render was REFUSED by the allowlist gate (only `node.py`/`check_nodes.py` exempt) — proceeded from record bytes. No shell-I/O-preference instruction received this session.
