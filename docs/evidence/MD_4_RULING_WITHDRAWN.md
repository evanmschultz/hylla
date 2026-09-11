# MD-4's ruling is WITHDRAWN — it was decided on an orchestrator framing that does not hold at bytes

The earlier ruling on this node (remove the public feature route, migrate six surfaces) was made on a
premise I supplied and had not checked. **The developer challenged it and was right.** The premise
fails on four independent counts, each verifiable in one read:

1. **The binary cannot contain it, structurally rather than by convention.**
   `crates/hylla-llm/Cargo.toml:24-26` states the mechanism: dev-dependency-only, and under resolver
   v2/v3 that is NOT unified into a `cargo build` of the binary. Feature unification is the exact
   hazard the old framing feared, and the resolver already closes it.
2. **A machine-checked gate already enforces it.** `cargo xtask test-doubles-guard` denies any
   NON-DEV dependency edge enabling the feature, and it runs inside `cargo xtask ci`. This is not the
   advisory comment the original objective argued against.
3. **There are no downstream crates.** No `publish` keys anywhere; these are path dependencies inside
   one workspace that ships a binary and a Tauri app. "Any downstream crate can enable it" presumes
   consumers that do not exist. Someone cloning the repo and deliberately wiring the double is doing
   it to their own build, which is not a boundary Hylla can or should police.
4. **The double is the RIGHT instrument, not a shortcut.** `crates/hylla-ingest/src/testing.rs` is an
   in-process fixed-vector `Embedder` — a FAITHFUL PORT DOUBLE at a ratified port. HYLLA §3 permits
   exactly this, and DL-190 already placed the real embeddings LOOPBACK HTTP FIXTURE in
   `hylla-test-support` for wire decoding, timeouts and error mapping. The integration-vs-mock split
   is already correct: HTTP fixture for the external API's wire, port double for pipeline tests that
   need AN embedder without asserting embedding behaviour.

**THE ORCHESTRATOR'S DEFECT, named so it is not repeated.** I relayed the droplet objective's claim —
*"any downstream crate can enable it and compile the fake into a production artifact"* — without
checking whether downstreams exist or whether resolver v2 already prevents unification. That turned a
solved problem into a proposed six-surface migration across ingest, llm, fe-api, enrich, mcp and
Tauri, and the developer ruled on it because I presented it as real. A premise I did not verify became
the basis of a decision.

**DISPOSITION: MD-4 needs no code work.** What it needs is for the OBJECTIVE to stop asserting a
reachability that resolver v2 and the shipped guard already prevent. The honest standing claim is
*"Hylla ships no public switch that compiles a double into a production build"* — which is TRUE
today, already enforced, and already tested.

*Falsifiable: a `cargo build --release` of the `hylla` binary containing `hylla_ingest::testing`; a
production dependency edge enabling `test-doubles` that `xtask test-doubles-guard` does not deny; a
published crates.io release of any `hylla-*` library crate.*
