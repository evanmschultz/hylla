## VERDICT

**Tier-2 is NOT the ceiling. Two stronger instruments exist, one of them stable-toolchain and enforced by the merge gate today.** Neither is free; both are forks, not fixes. I did not execute anything (read-only, cargo forbidden), so every "would compile / would fire" below is labelled.

No shell-I/O-preference directive was delivered to me this session. Reporting its absence as required.

---

## 1. UNCONSTRUCTIBLE by type — what the current shape permits

The property spans **two types in two crates**, and that asymmetry decides everything:

- `RunComposition` — `crates/hylla-runtime/src/lib.rs:281-307`, field `pub spawner: WorkflowAgentSpawner` (`:284`).
- `WorkflowAgentSpawner` — `crates/hylla-harness/src/workflow.rs:224`, private `audit: AuditDb` (`:227`), constructor `pub fn new(..., audit: AuditDb, ...)` (`:235-238`).

**(a) Private wrapper newtype around `AuditDb` — REFUTED.** A private `struct AuditHandle(AuditDb)` in `hylla-harness` does not close anything: the owning crate can always write `pub fn audit(&self) -> &AuditDb { &self.audit.0 }`. `#[deny(private_interfaces)]` only bites when the *private type* appears in a public signature, not when the crate unwraps it. **No arrangement inside a crate that must name `AuditDb` can stop that crate re-exposing it.** This is the crux and it is a language fact, not a code-shape fact: Rust has no "type T may not appear in this crate's public API" construct, and negative trait bounds (`impl !Trait`, RFC 1672) remain unstable, so a compile-time trait assertion cannot express it either.

**(b) NAMEABILITY REMOVAL — the only real tier-1, and it works only for the runtime half.**
`hylla_audit` is a direct dep of `hylla-runtime` (`Cargo.toml:24`), so `AuditDb` is nameable anywhere in the crate; **module privacy is worthless here** — `use hylla_audit::AuditDb;` compiles in any module. Making it unnameable requires a **crate split**: a `hylla-runtime-drive` crate holding `AdmittedRun` + `RunComposition` + `run_admitted`, carrying **no `hylla-audit` edge**. Then a member yielding one is `E0433`/`E0412` — the compiler enforces it on every build and the guard test is deleted, not weakened.

What has to move, all verified:
- `AdmittedRun` carries `hylla_audit::AdmissionRecord` (`lib.rs:147`). `crates/hylla-audit/src/model.rs` imports only `std` + `serde` (`:11-13`), so a **`hylla-audit-model` split is mechanically cheap** — `AuditDb` stays behind in `hylla-audit`.
- `admit_run` takes `&AuditDb` (`lib.rs:172`) and `admission.rs` names it at `:11,98,243`. To keep DL-283's "only constructor is `admit`" across a crate boundary you cannot expose a public `AdmittedRun::new`; the admission read/write would have to move behind a **port trait with one impl**, which collides with HYLLA §Discipline (traits-as-ports at ≥2-impl seams only). That is a genuine design tension, not a detail.
- The harness half still cannot be made unnameable — `hylla-harness/Cargo.toml:29` needs `hylla-audit` for the promote leg. Doing the same trick there means `hylla-harness` drops its `hylla-audit` edge in favour of a transcript-store port. Bigger again.

**(c) CHEAP, PARTIAL, AND UNDER-RATED: make the spawner opaque.** `resolve_spawner` returns a bare `WorkflowAgentSpawner` (`lib.rs:220-235`), and `RunComposition.spawner` is `pub`. Wrap it: `pub struct ResolvedSpawner(WorkflowAgentSpawner);` in `hylla-runtime`, private field, no accessor; `resolve_spawner -> ResolvedSpawner`; `RunComposition.spawner: ResolvedSpawner`. **This deletes the entire `hylla-harness` half of the property by privacy** — a future `pub fn audit()` on the spawner becomes unreachable *through the drive leg*, because the inner spawner is unreachable. Cost: two signature changes plus `Engine::new` taking `composition.spawner.0`. It does not stop a caller who builds their own spawner from `hylla_harness::WorkflowAgentSpawner::new`, but that caller already owns the `AuditDb` they passed in — **that is a scope question the orchestrator must settle, and it is the one thing that decides whether the harness site needs guarding at all.**

**(c)+(b) together are the complete tier-1**, and the residual guard shrinks to a five-line `toml` assertion that `hylla-runtime-drive`'s manifest carries no `hylla-audit` dependency — a closed grammar parsed by a real parser, not hand-rolled Rust lexing.

---

## 2. Mechanical instruments short of that

**`clippy::disallowed_types` — STABLE, ALREADY IN THE GATE, and I rate this the best value.** Confirmed against the stable clippy index via Context7: configured by `disallowed-types` in `clippy.toml`, entries are fully-qualified paths with optional `reason`, and the lint fires on both the `use` and the type path. It is on by default and inert until configured; under `-D warnings` (root CI `.github/workflows/ci.yml` lint job, and `cargo xtask ci`) it is a hard error. No new dependency, no licence question, nothing in the shipped binary.

It sees all three refuted shapes, because it operates on resolved `def_id` paths rather than text:
1. `pub disguised: fn() -> Wrapper<(), AuditDb>` — the path is named; no depth counter exists to fool. **Generic-argument and fn-pointer-return coverage is the one thing I did not verify by execution** — clippy's own example only shows a bare `BTreeMap`. Verify with a scratch crate before writing it into acceptance.
2. `pub extern "C" fn(&self) -> &AuditDb` — the ABI string is invisible to the lint; it is just a type path.
3. Private-trait-impl false positive — does not arise; the lint decides on the *type named*, never on reachability heuristics.

**Its real defect, and it is the enumerating defect again:** `clippy.toml` resolves per crate root, so denying `hylla_audit::AuditDb` inside today's `hylla-runtime` also fires on `admission.rs:11,98,243` and `lib.rs:51,172,194` — six legitimate sites needing `#[allow(clippy::disallowed_types)]`. A future author adding a seventh allow reopens the hole. **The allow is at least VISIBLE IN THE DIFF, which the parser's holes were not** — but it is an allowlist, and the ruling you cite would refute it as a permanent answer. **Under the crate split of (b) it needs ZERO allows and becomes redundant with unnameability**, which is the same statement from the other side.

**`cargo public-api` / rustdoc-JSON walk — strictly stronger semantically, blocked on toolchain.** It reads compiler-resolved API surface, so it sees all three shapes correctly *and* can follow `Deref`/`AsRef` associated types, which nothing else here can. Licence MIT, dev-tool only, so HYLLA §2's copyleft rule does not bind. **But rustdoc JSON is `-Z unstable-options`, nightly-only. `rust-toolchain.toml:2` pins `stable`, and every CI job is `dtolnay/rust-toolchain@stable` (`ci.yml:74,124`; `coverage.yml:68`) — no nightly anywhere in CI.** Nightly is installed on this machine only. So it would be an env-gated tier that reports SKIP in CI, which HYLLA rules "not a false pass, but not a pass" — i.e. it would guard nothing where it matters, plus a `FORMAT_VERSION` that breaks on nightly bumps. **Rejected on those grounds, not on capability.**

**Custom lint via `dylint`** — same nightly-driver problem, more weight. **No rustc or clippy lint expresses the property directly**, and none can.

---

## 3. What I would put to the orchestrator

Ordered by strength-per-cost:

1. **(c) opaque `ResolvedSpawner`** — cheap, deletes the harness half by privacy, and removes the scan site where refuted finding 2 landed. Do this regardless of what else is chosen.
2. **`clippy::disallowed_types` in `hylla-runtime`** — cheap, stable, gate-enforced, catches all three shapes; carries a six-entry visible allowlist as its stated residual. Verify the generic-arg case first.
3. **(b) crate split** — the only true UNCONSTRUCTIBLE, and it costs an `hylla-audit-model` split plus a one-impl admission port. Worth a fork, not a droplet.

**If the orchestrator takes none of these, tier-2 IS the ceiling and the recogniser's docs must be corrected.** Corrected coverage statement, one paragraph, cuttable as a droplet:

> This scan is a SYNTAX RECOGNISER over the declared text of two files, and it is a GUARD, not an oracle. It ranges over the NAME axis only: given a member its hand-rolled parser actually recognises, it decides on the type the member YIELDS rather than on what the member is called, so a renamed public field or accessor is caught. It does NOT establish the absence of a route, and it can UNDER-report as well as over-report. Known under-reporting, each measured: a yield whose token sits after a comma inside generic arguments (`fn() -> Wrapper<(), AuditDb>`) — the top-level-comma scan ends the member early and the token is never seen; any method carrying a qualifier the parser does not list (`extern`, and every future qualifier), which is skipped entirely; an opaque named wrapper, newtype or type alias whose declaration is not followed; a `Deref`/`AsRef` impl; a macro-generated member; a re-export through a third crate; and an impl block placed in a file other than the declaration site. Known over-reporting: a trait-impl member is treated as externally reachable without checking whether the TRAIT is public, so an impl of a private trait is reported as a violation on correct bytes. The earlier claim that the depth counter "can only over-report" is FALSE and is the direct cause of the first under-report above. Only two things below this scan are compile-enforced: `RunComposition` and `WorkflowAgentSpawner` expose no field or accessor spelled `audit` today, and the two `compile_fail` doctests in `lib.rs` lock exactly those two spellings and nothing else.

---

**Confidence.** HIGH on: the crate-split analysis, the newtype refutation, the nameability facts, the absence of a language-level construct, the nightly/CI blocker, and that `hylla-harness` does not re-export `AuditDb` (`lib.rs:32-55`). MEDIUM on `clippy::disallowed_types` covering shapes 1 and 2 — the lint and its config are documented and stable, but **generic-argument and fn-pointer-return coverage is inferred from "matches type paths", not executed**. **Not verified:** that the (c) wrapper compiles against `Engine::new`'s signature; that `production_compose.rs` (10 `AuditDb` mentions) survives (b) or (c) unchanged; the exact `#[allow]` count under option 2; `cargo public-api`'s current MSRV/format-version behaviour, which I took from general knowledge rather than a pinned doc.